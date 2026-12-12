//! The blocking-lot filter is an occupant filter that only overrides `IsOccupantTypeIncluded`. The base methods it keeps are repeated here, since they are private to the occupant filter module.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_i32_checked, read_u32_checked};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

/// Salt XOR-ed into the seed of the shared random generator.
pub const LOT_DEVELOPER_RANDOM_SALT: u32 = 0x6c09_c0f4;

/// Shared random generator for this module. It is seeded from the local time in seconds since Julian day 0 (a program-start generator), XOR-ed with [`LOT_DEVELOPER_RANDOM_SALT`] (just the salt when the date's julian day is 0). It is seeded on first use or by [`global_init`], not when the program loads.
pub static RANDOM: LazyLock<Mutex<Random>> =
    LazyLock::new(|| Mutex::new(Random::new(static_random_seed(local_now(), LOT_DEVELOPER_RANDOM_SALT)).game_static()));

/// Seeds [`RANDOM`] once.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}

/// The occupant type the blocking-lot filter keeps.
pub const BLOCKING_LOT_OCCUPANT_TYPE: u32 = 0x7475_8926;
/// Class ID reported by the occupant filter, which the blocking-lot filter inherits.
pub const CLSID_OCCUPANT_FILTER: u32 = 0xa9c7_4dc9;

/// Largest building count a saved lot developer may declare (far above any real city).
const MAX_SAVED_BUILDINGS: u32 = 1 << 20;

/// Blocking-lot occupant filter. Its constructor is inlined at call sites.
/// Destruction only drops the fields: there is no custom `Drop`.
pub struct BlockingLotOccupantFilter {}

impl BlockingLotOccupantFilter {
    /// The inlined constructor: vtables, refcount 0 (not behaviour: the trait defaults).
    pub fn new() -> Rc<Self> {
        Rc::new(Self {})
    }
}

impl Object for BlockingLotOccupantFilter {
    // Interface query accepts the serializable and occupant-filter interfaces and rejects all others.
    // Reference counting is left to the owner's `Rc`, not handled by this type.
    framework::interfaces! { BlockingLotOccupantFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for BlockingLotOccupantFilter {
    /// Checks the occupant's type through `IsOccupantTypeIncluded`. A missing occupant is not guarded against.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        self.is_occupant_type_included(occ.get_type())
    }

    /// Only [`BLOCKING_LOT_OCCUPANT_TYPE`] is included.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        occupant_type == BLOCKING_LOT_OCCUPANT_TYPE
    }

    /// Always includes the property holder: returns true.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for BlockingLotOccupantFilter {
    /// Writes the version tag 3 as a uint16. Succeeds only if no stream error occurred.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(3);
        !ostream.get_error()
    }

    /// Reads a uint16 and requires it to equal 3. Succeeds only if no stream error occurred.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut v = 0u16;
        istream.get_uint16(&mut v);
        if v != 3 {
            return false;
        }
        !istream.get_error()
    }

    framework::gzclsid! {
        /// Class ID of the occupant filter.
        return CLSID_OCCUPANT_FILTER
    }
}

// ------------------------------------------------------------------------------------------------
// LotDeveloper (sheet R-O0-06a): struct, COM, Init/Shutdown, tunables, boundary rules,
// Write/Read, the zot props, PickUnitToJoin and the Test* checks. The other slots are R-O0-06b..d.
// ------------------------------------------------------------------------------------------------

/// Interface ID of the message target 2 interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Set once, by the first call to Init.
pub static STATIC_INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Resource key of the tunables exemplar read by `ReadSimulatorTunableValues`.
pub const LOT_DEVELOPER_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xe8da_7677 };
/// The unsigned short tunable read at this point.
pub const PROP_TUNING_F118: u32 = 0x47e2_c400;
/// The three floats read into `desirability_threshold` and two other values
/// (a 32-bit float reference of its variant).
pub const PROP_TUNING_RGB: u32 = 0x47e2_c401;
/// The curve read at this point.
pub const PROP_TUNING_CURVE: u32 = 0x2a2d_7824;

/// The lot's zot prop kind (0xc999c45e): which zot prop the lot carries (0 = none).
pub const PROP_LOT_ZOT_KIND: u32 = 0xc999_c45e;
/// The zot kind tag of a prop occupant (0x48e95539).
pub const PROP_PROP_ZOT_KIND: u32 = 0x48e9_5539;
/// `TestPower`'s counter of days without power (0xe999b11f).
pub const PROP_NO_POWER_DAYS: u32 = 0xe999_b11f;
/// `TestTravel`'s counter (0x8999b10b).
pub const PROP_NO_TRAVEL_DAYS: u32 = 0x8999_b10b;
/// `TestDesirability`'s counter (0xc999e206).
pub const PROP_LOW_DESIRABILITY_DAYS: u32 = 0xc999_e206;
/// `PostMessage2` type of `AddBuildingZotProp` (data 1) and `RemoveBuildingZotProp` (data 2) for kind 6.
pub const MSG_ZOT_ROAD_ACCESS: u32 = <msg::ZotRoadAccess as MessageId>::ID;

/// The nine notifications registered by Init, in this order, on the message service.
pub const INIT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::DayNight,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::LotStateChanged,
    msg::LotConditionChanged,
    msg::TerrainEditA,
    msg::PoweredLotsChanged,
    msg::AdvisorSystemB,
    msg::ViewDirty
];
/// The same nine notifications, in the order used at shutdown.
pub const SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::LotStateChanged,
    msg::LotConditionChanged,
    msg::OccupantRemoved,
    msg::OccupantInserted,
    msg::DayNight,
    msg::TerrainEditA,
    msg::PoweredLotsChanged,
    msg::AdvisorSystemB,
    msg::ViewDirty
];
/// The ATM priority of AddTickableObject/RemoveTickableObject.
pub const ANIMATION_TICK_PRIORITY: u32 = 192;

/// Boundary lot texture rule: a texture, and an int whose low byte is the rotation and next byte the flip (0x100 = rotation 0, flipped). These are the bytes handed out by `GetBoundaryLotTexture`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoundaryLotTextureRule {
    pub texture: u32,
    pub rotation: u8,
    pub flip: u8,
}

/// Boundary rules as (key, texture, packed int) entries, inserted in this order by map indexing, filling both words.
pub const BOUNDARY_RULES: [(i32, u32, u32); 47] = [
    (0x0, 0x3000, 0),
    (0x1000, 0x2000, 0),
    (0x100, 0x2000, 1),
    (0x10, 0x2000, 2),
    (0x1, 0x2000, 3),
    (0x2000, 0x2600, 0),
    (0x200, 0x2600, 1),
    (0x20, 0x2600, 2),
    (0x2, 0x2600, 3),
    (0x1100, 0x2100, 1),
    (0x110, 0x2100, 2),
    (0x11, 0x2100, 3),
    (0x1001, 0x2100, 0),
    (0x1200, 0x2400, 1),
    (0x120, 0x2400, 2),
    (0x12, 0x2400, 3),
    (0x2001, 0x2400, 0),
    (0x2100, 0x2400, 256),
    (0x210, 0x2400, 257),
    (0x21, 0x2400, 258),
    (0x1002, 0x2400, 259),
    (0x1010, 0x2500, 0),
    (0x101, 0x2500, 1),
    (0x1020, 0x2900, 2),
    (0x102, 0x2900, 3),
    (0x2010, 0x2900, 0),
    (0x201, 0x2900, 1),
    (0x1110, 0x2200, 1),
    (0x111, 0x2200, 2),
    (0x1011, 0x2200, 3),
    (0x1101, 0x2200, 0),
    (0x1120, 0x2700, 2),
    (0x112, 0x2700, 3),
    (0x2011, 0x2700, 0),
    (0x1201, 0x2700, 1),
    (0x1210, 0x2800, 1),
    (0x121, 0x2800, 2),
    (0x1012, 0x2800, 3),
    (0x2101, 0x2800, 0),
    (0x2110, 0x2700, 256),
    (0x211, 0x2700, 257),
    (0x1021, 0x2700, 258),
    (0x1102, 0x2700, 259),
    (0x1112, 0x2300, 3),
    (0x2111, 0x2300, 0),
    (0x1211, 0x2300, 1),
    (0x1121, 0x2300, 2),
];

/// The record that Init allocates: four words and a rectangle of integers stored in each of
/// the city's 4x4-cell blocks (`DoDailySimulation` walks it).
#[derive(Clone, Debug, PartialEq)]
pub struct DailyScanState {
    pub word_0: u32,
    pub word_4: u32,
    pub word_8: u32,
    pub word_c: u32,
    pub rect: GridRect<i32>,
}

/// Plain-data core of [`LotDeveloper`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct LotDeveloperState {
    /// Whether initialization is done.
    pub initialized: bool,
    /// The terrain's `CellCountX` plus one.
    pub terrain_vertices_x: i32,
    /// The terrain's `CellWidth` times `CellCountX`.
    pub terrain_size_x: f32,
    /// The terrain's `CellWidth` times `CellCountZ`.
    pub terrain_size_z: f32,
    /// The city's `CellCountZ`.
    pub city_cells_z: i32,
    /// The city's `CellCountX`.
    pub city_cells_x: i32,
    /// The flag that `GetForceEmptyLotBaseTextures` reads.
    pub force_empty_lot_base_textures: bool,
    pub network_changed_flag: u8,
    pub unit_changed_flag: u8,
    pub has_demand: u8,
    pub sim_date_threshold: i32,
    /// An iterator into `buildings` (block, element), kept as the index from begin; None is
    /// the constructor's pair of nulls.
    pub buildings_cursor: Option<usize>,
    pub night_change_mode: u8,
    pub buildings_per_tick: u32,
    pub animation_tick_ms: u32,
    pub buildings_lit: bool,
    pub daily_state: i32,
    pub lots_visited: u32,
    pub update_road_access_pass: u8,
    pub update_designates_pass: u8,
    pub new_day_pass: u8,
    pub daily_scan: Option<Box<DailyScanState>>,
    pub state_change_days_limit: u16,
    pub occupancy_threshold_high: f32,
    pub occupancy_threshold_low: f32,
    /// The threshold used by `TestDesirability`.
    pub desirability_threshold: f32,
    pub flat_tolerance: f32,
    pub foundation_slope_limit: f32,
    pub default_lot_foundation_type: u32,
    pub default_building_foundation_type: u32,
    pub level_building_lot_enabled: bool,
    pub level_internal_vertices_enabled: bool,
    pub level_height_tolerance: f32,
    pub max_levelling_slope: f32,
    pub response_curve: ResponseCurve,
    /// A map from integers to `BoundaryLotTextureRule`.
    pub boundary_rules: BTreeMap<i32, BoundaryLotTextureRule>,
}

impl LotDeveloperState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            terrain_vertices_x: 0,
            terrain_size_x: 0.0,
            terrain_size_z: 0.0,
            city_cells_z: 0,
            city_cells_x: 0,
            force_empty_lot_base_textures: false,
            network_changed_flag: 1,
            unit_changed_flag: 1,
            has_demand: 0,
            sim_date_threshold: 0,
            buildings_cursor: None,
            night_change_mode: 0,
            buildings_per_tick: 8,
            animation_tick_ms: 200,
            buildings_lit: false,
            daily_state: 3,
            lots_visited: 0,
            update_road_access_pass: 0,
            update_designates_pass: 0,
            new_day_pass: 0,
            daily_scan: None,
            state_change_days_limit: 90,
            occupancy_threshold_high: 0.6,
            occupancy_threshold_low: 0.4,
            desirability_threshold: 0.2,
            flat_tolerance: 1.0,
            foundation_slope_limit: 1.0,
            default_lot_foundation_type: 0x890b_7312,
            default_building_foundation_type: 0x890b_7312,
            level_building_lot_enabled: true,
            level_internal_vertices_enabled: true,
            level_height_tolerance: 0.0,
            max_levelling_slope: 0.0,
            response_curve: ResponseCurve::new(),
            boundary_rules: BTreeMap::new(),
        }
    }
}

/// Lot developer. It implements the lot developer, message target and serializable interfaces.
/// Dropping it drops the boundary map, the curve and the deque. Entries are not released explicitly; the field drop glue handles them.
pub struct LotDeveloper {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    ref_count: framework::refcount::RefCount,
    /// Shared pointer to the message server, if set.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// Shared pointer to the building development simulator, if set.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// Shared pointer to the city interface, if set.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Shared pointer to the demolition simulator, if set.
    pub demolition: RefCell<Option<Rc<dyn DemolitionInterface>>>,
    /// Shared pointer to the lot manager, if set.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// Shared pointer to the occupant manager, if set.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// Shared pointer to the plumbing simulator, if set.
    pub plumbing_sim: RefCell<Option<Rc<dyn PlumbingSimulatorInterface>>>,
    /// Shared pointer to the prop manager, if set.
    pub prop_manager: RefCell<Option<Rc<dyn PropManagerInterface>>>,
    /// Shared pointer to the power simulator, if set.
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    /// Shared pointer to the flora simulator, if set.
    pub flora_sim: RefCell<Option<Rc<dyn FloraSimulatorInterface>>>,
    /// Shared pointer to the terrain, if set.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// Shared pointer to the traffic simulator, if set.
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    /// The blocking lot occupant filter that Init creates.
    pub blocking_lot_filter: RefCell<Option<Rc<BlockingLotOccupantFilter>>>,
    /// A deque (double-ended queue) of building occupants, each optional.
    pub buildings: RefCell<VecDeque<Option<Rc<dyn BuildingOccupantInterface>>>>,
    /// A safe-list iterator over lots, if set.
    pub lot_iterator: RefCell<Option<Rc<SafeListIterator_Lot>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<LotDeveloperState>,
}

/// Generates the by-value getter and setter of every plain `Copy` field of the state, so no borrow guard
/// ever escapes a call.
macro_rules! state_accessors {
    ($($get:ident, $set:ident: $ty:ty;)*) => {
        $(
            pub fn $get(&self) -> $ty {
                self.st.borrow().$get
            }
            pub fn $set(&self, v: $ty) {
                self.st.borrow_mut().$get = v;
            }
        )*
    };
}

/// Generates scoped shared and exclusive views of every non-`Copy` field of the state. The guards borrow the
/// state cell, so they are held only for the statement that uses them.
macro_rules! state_ref_accessors {
    ($($field:ident, $shared:ident, $exclusive:ident: $ty:ty;)*) => {
        $(
            pub fn $shared(&self) -> std::cell::Ref<'_, $ty> {
                std::cell::Ref::map(self.st.borrow(), |s| &s.$field)
            }
            pub fn $exclusive(&self) -> std::cell::RefMut<'_, $ty> {
                std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.$field)
            }
        )*
    };
}

impl LotDeveloper {
    state_accessors! {
        initialized, set_initialized: bool;
        terrain_vertices_x, set_terrain_vertices_x: i32;
        terrain_size_x, set_terrain_size_x: f32;
        terrain_size_z, set_terrain_size_z: f32;
        city_cells_z, set_city_cells_z: i32;
        city_cells_x, set_city_cells_x: i32;
        force_empty_lot_base_textures, set_force_empty_lot_base_textures: bool;
        network_changed_flag, set_network_changed_flag: u8;
        unit_changed_flag, set_unit_changed_flag: u8;
        has_demand, set_has_demand: u8;
        sim_date_threshold, set_sim_date_threshold: i32;
        buildings_cursor, set_buildings_cursor: Option<usize>;
        night_change_mode, set_night_change_mode: u8;
        buildings_per_tick, set_buildings_per_tick: u32;
        animation_tick_ms, set_animation_tick_ms: u32;
        buildings_lit, set_buildings_lit: bool;
        daily_state, set_daily_state: i32;
        lots_visited, set_lots_visited: u32;
        update_road_access_pass, set_update_road_access_pass: u8;
        update_designates_pass, set_update_designates_pass: u8;
        new_day_pass, set_new_day_pass: u8;
        state_change_days_limit, set_state_change_days_limit: u16;
        occupancy_threshold_high, set_occupancy_threshold_high: f32;
        occupancy_threshold_low, set_occupancy_threshold_low: f32;
        desirability_threshold, set_desirability_threshold: f32;
        flat_tolerance, set_flat_tolerance: f32;
        foundation_slope_limit, set_foundation_slope_limit: f32;
        default_lot_foundation_type, set_default_lot_foundation_type: u32;
        default_building_foundation_type, set_default_building_foundation_type: u32;
        level_building_lot_enabled, set_level_building_lot_enabled: bool;
        level_internal_vertices_enabled, set_level_internal_vertices_enabled: bool;
        level_height_tolerance, set_level_height_tolerance: f32;
        max_levelling_slope, set_max_levelling_slope: f32;
    }
    state_ref_accessors! {
        daily_scan, daily_scan_ref, daily_scan_mut: Option<Box<DailyScanState>>;
        response_curve, response_curve_ref, response_curve_mut: ResponseCurve;
        boundary_rules, boundary_rules_ref, boundary_rules_mut: BTreeMap<i32, BoundaryLotTextureRule>;
    }
}

use framework::x86::cvttss2si;

/// `SL::spMS2` as the message server.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The animation tick manager service, fetched the same way in Init and Shutdown.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_lib::sl_accessor::atm_typed()
}

/// Posts a message of `msg_type` with data `d1` and zero for the other data fields, to the message service. The lot is attached as the message's unknown object.
fn post_message2_lot(msg_type: u32, d1: u32, lot: &Rc<dyn LotInterface>) {
    let ms2 = sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    let unknown: Rc<dyn Object> = lot.clone();
    ::av_lib::utility::broadcast_message2(msg_type, d1, 0, 0, 0, Some(unknown), &svc);
}

/// Looks up a property by ID and returns its variant. The typed overloads read the value from that variant.
fn prop_variant(h: &dyn PropertyHolderInterface, id: u32) -> Option<Rc<dyn VariantInterface>> {
    h.get_property(id).map(|p| p.get_property_value())
}
/// Reads the `u16` property `id`, or returns `current` when the property is absent or does not hold a `u16`.
fn get_property_u16(h: &dyn PropertyHolderInterface, id: u32, current: u16) -> u16 {
    let mut v = current;
    if prop_variant(h, id).is_some_and(|var| var.get_val_uint16(&mut v) & 0xff != 0) { v } else { current }
}
/// Reads the `u32` property `id`, or returns `current` when the property is absent or does not hold a `u32`.
fn get_property_u32(h: &dyn PropertyHolderInterface, id: u32, current: u32) -> u32 {
    let mut v = current;
    if prop_variant(h, id).is_some_and(|var| var.get_val_uint32(&mut v) & 0xff != 0) { v } else { current }
}
/// Reads the `f32` property `id`, or returns `current` when the property is absent or does not hold a `f32`.
fn get_property_f32(h: &dyn PropertyHolderInterface, id: u32, current: f32) -> f32 {
    let mut v = current;
    if prop_variant(h, id).is_some_and(|var| var.get_val_float32(&mut v) & 0xff != 0) { v } else { current }
}
/// Reads the `bool` property `id`, or returns `current` when the property is absent or does not hold a `bool`.
fn get_property_bool(h: &dyn PropertyHolderInterface, id: u32, current: bool) -> bool {
    let mut v = current;
    if prop_variant(h, id).is_some_and(|var| var.get_val_bool(&mut v) & 0xff != 0) { v } else { current }
}

/// The lot's property holder, obtained from the lot. No null check is done.
fn lot_holder(lot: &dyn LotInterface) -> Rc<dyn PropertyHolderInterface> {
    lot.as_property_holder().expect("cISC4Lot::AsPropertyHolder null (the original crashes)")
}

/// The counter idiom of the Test* functions and `AddBuildingZotProp`: `GetProperty`; none,
/// AddProperty(id, 0, false) and `GetProperty` again; then `GetPropertyValue`.
fn counter_variant(h: &dyn PropertyHolderInterface, id: u32) -> Rc<dyn VariantInterface> {
    let p = if let Some(p) = h.get_property(id) {
        p
    } else {
        h.add_property_u32(id, 0, false);
        h.get_property(id).expect("GetProperty after AddProperty")
    };
    p.get_property_value_mut()
}

/// The value of `*variant->AsUint32()`.
fn variant_u32(v: &dyn VariantInterface) -> u32 {
    v.as_uint32_2()
}

/// Adds a prop of `prop_type` at `pos` and returns the occupant it creates. The result is used without a null check.
/// The rotation is the view rotation value, as `GetZoomAndRotation` reads it.
fn add_lot_prop_at_view_rotation(
    pm: &Rc<dyn PropManagerInterface>,
    prop_type: u32,
    pos: &[f32; 3],
) -> Rc<dyn OccupantInterface> {
    let (mut zoom, mut rotation) = (0i32, 0i32);
    ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
    pm.add_lot_prop_rc(prop_type, pos, rotation).expect("AddLotProp: null occupant (the original crashes on it)")
}

impl LotDeveloper {
    /// Builds a lot developer with defaults: everything is zero except two flags set to 1, counters 8, 200, 3 and 90, four floats (0.6, 0.4, 0.2, 1.0), a float of 1.0, the word 0x890b7312 in two fields, two more flags set to 1, an empty curve and an empty map.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            ms2: RefCell::new(None),
            building_development_sim: RefCell::new(None),
            city: RefCell::new(None),
            demolition: RefCell::new(None),
            lot_manager: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            plumbing_sim: RefCell::new(None),
            prop_manager: RefCell::new(None),
            power_sim: RefCell::new(None),
            flora_sim: RefCell::new(None),
            terrain: RefCell::new(None),
            traffic_sim: RefCell::new(None),
            blocking_lot_filter: RefCell::new(None),
            buildings: RefCell::new(VecDeque::new()),
            lot_iterator: RefCell::new(None),
            st: RefCell::new(LotDeveloperState::new()),
        })
    }

    /// The message target subobject.
    pub fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn bds(&self) -> Rc<dyn BuildingDevelopmentSimulatorInterface> {
        self.building_development_sim
            .borrow()
            .clone()
            .expect("+0x28 spBuildingDevelopmentSim null (the original crashes)")
    }
    fn city_rc(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("+0x30 spCity null (the original crashes)")
    }
    fn lot_manager_rc(&self) -> Rc<dyn LotManager> {
        self.lot_manager.borrow().clone().expect("+0x40 spLotManager null (the original crashes)")
    }
    fn prop_manager_rc(&self) -> Rc<dyn PropManagerInterface> {
        self.prop_manager.borrow().clone().expect("+0x58 spPropManager null (the original crashes)")
    }
    fn power_sim_rc(&self) -> Rc<dyn PowerSimulatorInterface> {
        self.power_sim.borrow().clone().expect("+0x60 spPowerSim null (the original crashes)")
    }
    fn traffic_sim_rc(&self) -> Rc<dyn TrafficSimulatorInterface> {
        self.traffic_sim.borrow().clone().expect("+0x90 spTrafficSim null (the original crashes)")
    }

    /// Loads tunables from the tuning exemplar found in the resource manager. When there is none, the lookup yields false and nothing is loaded.
    /// Resets a u16 and three floats to defaults 0.2, 0.6, 0.4. If the RGB property is present, its first three float values replace them, stored in reverse order. Then reads further floats, words and bools, and the response curve from the curve property.
    /// Returns 0. A missing resource manager also returns 0.
    pub fn read_simulator_tunable_values(&self) -> u32 {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return 0 };
        let Some(exemplar) = rm
            .get_resource(&LOT_DEVELOPER_TUNING_KEY, IID_ISC_RES_EXEMPLAR)
            .and_then(|b| b.role::<dyn ResExemplarInterface>())
        else {
            return 0;
        };
        let holder = exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let h = &*holder;
        self.set_state_change_days_limit(get_property_u16(h, PROP_TUNING_F118, self.state_change_days_limit()));
        self.set_desirability_threshold(0.2);
        self.set_occupancy_threshold_high(0.6);
        self.set_occupancy_threshold_low(0.4);
        if let Some(p) = h.get_property(PROP_TUNING_RGB) {
            let var = p.get_property_value_mut();
            let f = var.float32_values();
            // The count is not checked: a short array reads as 0.
            self.set_desirability_threshold(f.first().copied().unwrap_or_default());
            self.set_occupancy_threshold_low(f.get(1).copied().unwrap_or_default());
            self.set_occupancy_threshold_high(f.get(2).copied().unwrap_or_default());
        }
        self.set_flat_tolerance(get_property_f32(h, 0xe900_ea24, self.flat_tolerance()));
        self.set_foundation_slope_limit(get_property_f32(h, 0xe900_ea25, self.foundation_slope_limit()));
        self.set_default_lot_foundation_type(get_property_u32(h, 0xe900_ea26, self.default_lot_foundation_type()));
        self.set_default_building_foundation_type(get_property_u32(
            h,
            0x6916_516b,
            self.default_building_foundation_type(),
        ));
        self.set_level_building_lot_enabled(get_property_bool(h, 0xe900_ea27, self.level_building_lot_enabled()));
        self.set_level_internal_vertices_enabled(get_property_bool(
            h,
            0xe900_ea28,
            self.level_internal_vertices_enabled(),
        ));
        self.set_level_height_tolerance(get_property_f32(h, 0xe900_ea29, self.level_height_tolerance()));
        self.set_max_levelling_slope(get_property_f32(h, 0xe900_ea2a, self.max_levelling_slope()));
        self.set_animation_tick_ms(get_property_u32(h, 0xe900_ea2b, self.animation_tick_ms()));
        self.set_buildings_per_tick(get_property_u32(h, 0xe900_ea2c, self.buildings_per_tick()));
        if let Some(p) = h.get_property(PROP_TUNING_CURVE) {
            self.response_curve_mut().set_response_curve_data_from_property(Some(&*p));
        }
        0
    }

    /// Fills the boundary rules map with the 47 entries. A key already present is overwritten.
    pub fn init_boundary_rules(&self) {
        let mut m = self.boundary_rules_mut();
        for &(key, texture, rf) in &BOUNDARY_RULES {
            m.insert(
                key,
                BoundaryLotTextureRule { texture, rotation: rf.trunc::<u8>(), flip: (rf >> 8).trunc::<u8>() },
            );
        }
    }

    /// Removes the lot's props whose zot kind equals `kind`. Returns true if any was removed.
    /// Releasing the removed list entries is handled by normal drop.
    pub fn remove_lot_prop(&self, lot: &Rc<dyn LotInterface>, kind: u32) -> bool {
        let pm = self.prop_manager_rc();
        let mut props: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        pm.get_lot_props(&mut props, Some(lot));
        let mut removed = false;
        for occ in &props {
            let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder null (the original crashes)");
            if let Some(p) = h.get_property(PROP_PROP_ZOT_KIND)
                && p.get_property_value_mut().as_uint32_2() == kind
            {
                pm.remove_prop_a(Some(occ));
                removed = true;
            }
        }
        removed
    }

    /// Does nothing unless the lot has a zot kind prop. Kind 6 posts a road-access message (data 2, with the lot) and continues only if the lot's kind is 6. Any other kind must match, where 0 means any.
    /// A nonzero current kind has its prop removed, and the stored kind becomes 0.
    pub fn remove_building_zot_prop_kind(&self, lot: &Rc<dyn LotInterface>, kind: u32) {
        let h = lot_holder(&**lot);
        let Some(p) = h.get_property(PROP_LOT_ZOT_KIND) else { return };
        let var = p.get_property_value_mut();
        let cur = variant_u32(&*var);
        if kind == 6 {
            post_message2_lot(MSG_ZOT_ROAD_ACCESS, 2, lot);
            if cur != 6 {
                return;
            }
            self.remove_lot_prop(lot, cur);
        } else {
            if kind != 0 && cur != kind {
                return;
            }
            if cur != 0 {
                self.remove_lot_prop(lot, cur);
            }
        }
        var.set_val_uint32(0);
    }

    /// Kind 6 posts a road-access message (data 1).
    /// Sets the lot's zot kind prop, adding it if missing. A nonzero current kind at or below `kind` is kept. Otherwise its prop is removed and the value becomes `kind`.
    /// The position comes from the building's position and bounding-box top when the lot has a building; otherwise from the lot's centre. Y is raised by 3.0, a prop of `prop_type` is added there, its removal flags are set to 3, and its zot kind is set to `kind`.
    pub fn add_building_zot_prop(&self, lot: &Rc<dyn LotInterface>, prop_type: u32, kind: u32) {
        let building = lot.get_building();
        let cfg = lot.get_lot_configuration();
        let primary = cfg.as_ref().and_then(|c| c.get_primary_building_configuration_object());
        if kind == 6 {
            post_message2_lot(MSG_ZOT_ROAD_ACCESS, 1, lot);
        }
        let h = lot_holder(&**lot);
        let var = counter_variant(&*h, PROP_LOT_ZOT_KIND);
        let cur = variant_u32(&*var);
        if cur <= kind && cur != 0 {
            return;
        }
        if cur != 0 {
            self.remove_lot_prop(lot, cur);
        }
        var.set_val_uint32(kind);
        let mut pos = [0f32; 3];
        let y = if building.is_some() && cfg.is_some() && primary.is_some() {
            let mut rotation = 0i32;
            self.get_position_for_building(Some(lot), &mut pos, &mut rotation);
            let occ = lot.get_building().expect("cISC4Lot::GetBuilding").as_occupant();
            let (mut min, mut max) = ([0f32; 3], [0f32; 3]);
            occ.get_bounding_box(&mut min, &mut max);
            max[1]
        } else {
            lot.get_center(&mut pos);
            pos[1]
        };
        pos[1] = y + 3.0f32;
        let pm = self.prop_manager_rc();
        let prop = add_lot_prop_at_view_rotation(&pm, prop_type, &pos);
        prop.set_removal_flags(3);
        prop.as_property_holder()
            .expect("cISC4Occupant::AsPropertyHolder null (the original crashes)")
            .add_property_u32(PROP_PROP_ZOT_KIND, kind, false);
    }

    /// For a lot with no business unit, a building type and profile purpose 5 to 8, looks at the surrounding lots selected by bit masks 1, 2, 4 and 8.
    /// A neighbour qualifies if it has a building type, is past state 1 or already has a unit, has the same purpose and, for purpose 5, a building. Otherwise it needs road access, its own or its travel designate's.
    /// The shared generator picks one candidate. Its unit is joined by this lot; a new business unit is created if the candidate has none.
    /// For purpose 5, the unit's first member becomes the lot's travel designate. The other members have a flag set.
    pub fn pick_unit_to_join(&self, lot: &Rc<dyn LotInterface>) {
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        if lot.get_unit().is_some() {
            return;
        }
        let building_type = lot.get_building_type(true);
        if building_type == 0 {
            return;
        }
        let bds = self.bds();
        let purpose = bds.get_building_profile(building_type.cast_unsigned()).purpose;
        if purpose.wrapping_sub(5) > 3 {
            return;
        }
        let lm = self.lot_manager_rc();
        let mut around: Vec<Rc<dyn LotInterface>> = Vec::new();
        for dir in [1, 2, 4, 8] {
            lm.get_lots_surrounding_lot(Some(lot), &mut around, dir);
        }
        let mut candidates: Vec<Rc<dyn LotInterface>> = Vec::new();
        for other in &around {
            let t = other.get_building_type(true);
            if t == 0 {
                continue;
            }
            if (other.get_state().0.cast_signed()) <= 1 && other.get_unit().is_none() {
                continue;
            }
            let p = bds.get_building_profile(t.cast_unsigned());
            if p.purpose != purpose {
                continue;
            }
            let take = if p.purpose == 5 {
                other.get_building().is_some()
            } else if other.has_road_access() {
                true
            } else {
                other.get_travel_designate().is_some_and(|d| d.has_road_access())
            };
            if take {
                candidates.push(other.clone());
            }
        }
        let n = candidates.len().trunc::<i32>();
        if n > 0 {
            let i = RANDOM
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .random_uint32_uniform(n.cast_unsigned());
            let chosen = &candidates[i as usize];
            let unit: Rc<dyn BusinessUnitInterface> = if let Some(u) = chosen.get_unit() {
                u
            } else {
                let u: Rc<dyn BusinessUnitInterface> = crate::lot::BusinessUnit::new();
                u.add(Some(chosen));
                u
            };
            unit.add(Some(lot));
            if purpose == 5 {
                let members = unit.get_members();
                lot.set_travel_designate(members.first());
            } else {
                self.set_unit_changed_flag(1);
            }
        }
    }

    /// The lot is powered if it needs no power (no building, or it does not need power), the `CheatIgnorePower` cheat is on, or the power simulator reports power at its cell.
    /// The cell is the lot's location without a building. With a building, it is the bounding box centre divided by twice the cell width (X and Z), truncated.
    /// The stored has-power flag is updated when it changes: 0 to 1 counts as unpowered, 1 to 0 as powered.
    /// Unpowered and needing power: increments the no-power days prop, adds building zot prop 4 of type 0x0fd10000, and returns whether the count is below 3.
    /// Otherwise the counter is reset to 0, building zot prop 4 is removed, and the function returns 2.
    pub fn test_power(&self, lot: &Rc<dyn LotInterface>, _x: i32, _z: i32) -> i32 {
        let h = lot_holder(&**lot);
        let var = counter_variant(&*h, PROP_NO_POWER_DAYS);
        let count = variant_u32(&*var);
        let building = lot.get_building();
        let needs_power = match &building {
            None => true,
            Some(_) => lot.get_needs_power(),
        };
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let ignore = self.bds().cheat_ignore_power();
        let powered = if !ignore && needs_power {
            let (x, z) = match &building {
                None => {
                    let (mut x, mut z) = (0i32, 0i32);
                    lot.get_location(&mut x, &mut z);
                    (x, z)
                }
                Some(b) => {
                    let occ = b.as_occupant();
                    let mut min = [1.0f32, 1.0, 1.0];
                    let mut max = [0.0f32; 3];
                    occ.get_bounding_box(&mut min, &mut max);
                    let city = self.city_rc();
                    let sx = min[0] + max[0];
                    let wx = city.cell_width_x();
                    let x = cvttss2si(sx / (wx + wx));
                    let sz = min[2] + max[2];
                    let wz = city.cell_width_z();
                    let z = cvttss2si(sz / (wz + wz));
                    (x, z)
                }
            };
            self.power_sim_rc().is_powered(x, z)
        } else {
            true
        };
        let has = lot.get_has_power();
        let bump = if has == powered {
            !powered && needs_power
        } else {
            lot.set_has_power(powered);
            let cond = lot.get_condition().0;
            if powered {
                if cond == 1 {
                    lot.set_condition(Lot_BuildingCondition(0));
                }
                false
            } else {
                if cond == 0 {
                    lot.set_condition(Lot_BuildingCondition(1));
                }
                needs_power
            }
        };
        if bump {
            let n = count.wrapping_add(1);
            var.set_val_uint32(n);
            self.add_building_zot_prop(lot, 0x0fd1_0000, 4);
            return i32::from(n < 3);
        }
        var.set_val_uint32(0);
        if building.is_some() {
            self.remove_building_zot_prop_kind(lot, 4);
        }
        2
    }

    /// Applies only to states 1, 3 and 4.
    /// Purposes 5 to 8 need organic road access. Purpose 1 needs road and job access, and a zero traffic trip length at (x, z) also fails. Other purposes need road access when a travel job count for types 1, 2 or 3 is positive; the job counts are fetched first.
    /// A failure increments the no-travel days prop. With no access, zot prop 6 is added and the function returns whether the count is below 3. A zero trip length in state 3 adds zot prop 7 from 3 days, and returns false from 7 days.
    /// Otherwise the counter is cleared, zot props 6 and 7 are removed, and the function returns true.
    pub fn test_travel(
        &self,
        lot: &Rc<dyn LotInterface>,
        profile: &BuildingOccupant_BuildingProfile,
        x: i32,
        z: i32,
    ) -> bool {
        let state = lot.get_state().0;
        if state <= 4 && (26u32 >> state) & 1 != 0 {
            let purpose = profile.purpose;
            let mut no_trip = false;
            let access = if purpose.wrapping_sub(5) < 4 {
                lot.has_organic_road_access(BuildingOccupant_PurposeType(purpose))
            } else if purpose == 1 {
                let a = if lot.has_road_access() { lot.has_job_access() } else { false };
                let grid =
                    self.traffic_sim_rc().get_trip_length_map().expect("GetTripLengthMap null (the original crashes)");
                no_trip = grid.get_cell_value(x, z) == 0;
                a
            } else {
                let mut jobs = [0f32; 4];
                lot.get_jobs(&mut jobs);
                if lot.get_travel_jobs(BuildingOccupant_WealthType(1)) > 0.0
                    || lot.get_travel_jobs(BuildingOccupant_WealthType(2)) > 0.0
                    || lot.get_travel_jobs(BuildingOccupant_WealthType(3)) > 0.0
                {
                    lot.has_road_access()
                } else {
                    true
                }
            };
            if no_trip || !access {
                let h = lot_holder(&**lot);
                let var = counter_variant(&*h, PROP_NO_TRAVEL_DAYS);
                let n = variant_u32(&*var).wrapping_add(1);
                var.set_val_uint32(n);
                if !access {
                    self.add_building_zot_prop(lot, 0x107a_0000, 6);
                    return n < 3;
                }
                if state == 3 {
                    if n >= 7 {
                        self.add_building_zot_prop(lot, 0x1c44_0000, 7);
                        return false;
                    }
                    if n >= 3 {
                        self.add_building_zot_prop(lot, 0x1c44_0000, 7);
                        return true;
                    }
                }
                self.remove_building_zot_prop_kind(lot, 6);
                self.remove_building_zot_prop_kind(lot, 7);
                return true;
            }
        }
        let h = lot_holder(&**lot);
        if let Some(p) = h.get_property(PROP_NO_TRAVEL_DAYS) {
            p.get_property_value_mut().set_val_uint32(0);
        }
        self.remove_building_zot_prop_kind(lot, 6);
        self.remove_building_zot_prop_kind(lot, 7);
        true
    }

    /// A livable lot whose developer type (from purpose and occupant wealth) is not purpose 5, and whose desirability at (x, z), divided by 100.0, is below the threshold, increments the low-desirability days prop. It passes while the count is at most 2 plus a random value in 0 to 7.
    /// That random value comes from a fresh generator seeded with (x << 16) + z.
    /// Purpose 5 passes. Every other case clears the counter and passes.
    pub fn test_desirability(&self, lot: &dyn LotInterface, x: i32, z: i32) -> bool {
        let h = lot_holder(lot);
        let var = counter_variant(&*h, PROP_LOW_DESIRABILITY_DAYS);
        let count = variant_u32(&*var);
        if lot.is_in_livable_state() {
            let building_type = lot.get_building_type(false);
            let bds = self.bds();
            let profile = bds.get_building_profile(building_type.cast_unsigned());
            let wealth = lot.get_occupant_wealth();
            let dt = bds.get_developer_type(BuildingOccupant_PurposeType(profile.purpose), wealth);
            if let Some(dev) = bds.get_developer_by_type(dt) {
                if dev.get_purpose() == 5 {
                    return true;
                }
                let map = dev.get_desirability_map().expect("GetDesirabilityMap null (the original crashes)");
                let d = map.get_cell_value(x, z);
                let desirability = f32::from(d) / 100.0f32;
                if self.desirability_threshold() > desirability {
                    let mut r = Random::new(x.wrapping_shl(16).wrapping_add(z).cast_unsigned());
                    let limit = r.random_sint32_range_uniform(0, 7).cast_unsigned();
                    let n = count.wrapping_add(1);
                    var.set_val_uint32(n);
                    return n <= limit.wrapping_add(2);
                }
            }
        }
        var.set_val_uint32(0);
        true
    }
}

// ------------------------------------------------------------------------------------------------
// LotDeveloper (sheet R-O0-06b): the daily lot scan (UpdateLot and TestWater/Condition/
// CoffeeBar), the building deque (insert/remove, night lighting), lot props, flora and network
// nodes, DoPowerChanged, DoMessage and the demolition helpers.
// ------------------------------------------------------------------------------------------------

/// Simulator type ID for the lot developer.
pub const LOT_DEVELOPER_SIMULATOR_TYPE: i32 = 0x6818_e5c9;
/// `TestWater`'s counter of days without water (0x8999b20b).
pub const PROP_NO_WATER_DAYS: u32 = 0x8999_b20b;
/// Per-condition step for abandoned lots (state 4), indexed by condition.
pub const ABANDONED_CONDITION_STEP: [i32; 4] = [1, 1, 2, 3];
/// The prop property `LightBuildingAndProps` tests (bool, 0x4a9f188b): lit at night.
pub const PROP_NIGHT_LIT: u32 = 0x4a9f_188b;
/// The occupant message `LightBuildingAndProps` posts to those props (0x09d8e0b6).
pub const MSG_PROP_NIGHT_LIT: u32 = <msg::OccupantLitChanged as MessageId>::ID;
/// Occupant type of a prop (0xa823821e, `LightBuildingAndProps`).
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;
/// Occupant type of a building (Data3 of the occupant inserted/removed messages).
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Occupant type of a network piece (Data3 of the same messages; also `RemoveNetworkConnectionNodes`).
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// Interface ID of the network occupant interface, as used when removing network connection nodes.
pub const IID_NETWORK_OCCUPANT: u32 = 0xa821_ef94;
/// The network flag a connection node keeps (HasNetworkFlag(0x200000)).
pub const NETWORK_FLAG_CONNECTION_NODE: u32 = 0x0020_0000;
/// The message `DoMessage` posts after switching the night buildings (0xa6b79621).
pub const MSG_NIGHT_CHANGE_DONE: u32 = <msg::PostViewRefresh as MessageId>::ID;

/// The coffee bar lot configuration and building type of `TestCoffeeBar`.
pub const COFFEE_BAR_LOT_CONFIGURATION: u32 = 0x6000_0c40;
pub const COFFEE_BAR_BUILDING_TYPE: u32 = 0x05b8_0000;

/// Night-change mode 2 lights the buildings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NightChangeMode(pub u32);

/// The first entry is the clock-check cadence (the guard stores the u64 1024, so the second entry,
/// the trend, is 0).
pub static TIMER_HISTORY_VISIT_LOTS: [std::sync::atomic::AtomicI32; 2] =
    [std::sync::atomic::AtomicI32::new(1024), std::sync::atomic::AtomicI32::new(0)];

/// The inline dynamic limit timer used by `do_daily_simulation`: deadline, counter, step (the history's first field) and the timed-out flag.
struct VisitLotsTimer {
    deadline: u64,
    count: i32,
    interval: i32,
    timed_out: bool,
}

/// The limit timer's milliseconds-to-cycles coefficient, shared by every limit timer: 1.0 until
/// the simulator calibrates it (the deterministic takeover fixes it to the virtual clock's units).
fn millisecs_to_cycles_coeff() -> f32 {
    ::av_lib::limit_timer::limit_timer_coeffs().1
}

/// `mach_absolute_time()`, the clock of the dynamic limit timer, in the units the coefficient converts to.
fn mach_absolute_time() -> u64 {
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::mach_absolute_time()
}

use framework::x86::cvttss2si64 as cvtt64;

impl VisitLotsTimer {
    /// The inline constructor: deadline = now + `sMillisecsToCyclesCoeff * 5.0f` as u64 (above
    /// 2^63: subtract, convert and set the top bit).
    fn start() -> Self {
        let now = mach_absolute_time();
        let cycles_f = millisecs_to_cycles_coeff() * 5.0f32;
        let adjusted_f = cycles_f - 9.223_372e18f32;
        let add = if cycles_f >= 9.223_372e18f32 {
            (cvtt64(adjusted_f).cast_unsigned()) ^ 0x8000_0000_0000_0000
        } else {
            cvtt64(cycles_f).cast_unsigned()
        };
        Self {
            deadline: add.wrapping_add(now),
            count: 0,
            interval: TIMER_HISTORY_VISIT_LOTS[0].load(Ordering::Relaxed),
            timed_out: false,
        }
    }
    /// The loop head: add the step and, with the low 10 bits zero, compare the deadline with the
    /// clock (signed); true to stop.
    fn out_of_time(&mut self) -> bool {
        self.count = self.count.wrapping_add(self.interval);
        if (self.count.trunc::<u16>()).trailing_zeros() >= 10
            && (self.deadline.wrapping_sub(mach_absolute_time()).cast_signed()) < 0
        {
            self.timed_out = true;
            return true;
        }
        self.timed_out
    }
}

/// Drop for the visit-lots timer, shared with `land_value_simulator.rs`; the count is checked against the visit-lots timer history.
fn visit_lots_timer_drop(t: &mut VisitLotsTimer) {
    let h = &TIMER_HISTORY_VISIT_LOTS;
    let mut v = [h[0].load(Ordering::Relaxed).cast_unsigned(), h[1].load(Ordering::Relaxed).cast_unsigned()];
    crate::land_value_simulator::dynamic_limit_timer_dtor(t.count.cast_unsigned(), &mut v);
    h[0].store(v[0].cast_signed(), Ordering::Relaxed);
    h[1].store(v[1].cast_signed(), Ordering::Relaxed);
}

/// Resets the lot iterator to the start of its list, if it has one.
pub(crate) fn lot_iterator_reset(it: &SafeListIterator_Lot) {
    it.reset();
}

/// The inline step of `DoDailySimulation`: none when the list is null or the node is its end; else
/// the node's lot, the iterator already on the next node. See [`lot_iterator_reset`].
pub(crate) fn lot_iterator_next(it: &SafeListIterator_Lot) -> Option<Rc<dyn LotInterface>> {
    it.next_value().map(|l| l.0)
}

/// `SL::sp24HourClock` (the `av_iface::sl` slot; `OnCityInit` fills it).
fn sp_24_hour_clock() -> Option<Rc<dyn TwentyFourHourClockInterface>> {
    ctx().try_clock_24_hour()
}

/// Adds a retaining-wall occupant for the lot, implemented in av_lib; the result is not used here.
fn add_retaining_wall_occupant(lot: &Rc<dyn LotInterface>, b: bool) {
    ::av_lib::lot_retaining_wall_occupant::LotRetainingWallOccupant::add_retaining_wall_occupant(lot, b);
}

/// Updates the retaining walls around the lot, implemented in av_lib.
fn update_surrounding_retaining_walls(lot: &Rc<dyn LotInterface>) {
    ::av_lib::lot_retaining_wall_occupant::LotRetainingWallOccupant::update_surrounding_retaining_walls(lot);
}

/// Adds a lot prop of the given type, position and rotation, and returns the occupant it creates. The caller tags it with a lot tag.
fn add_lot_prop_occupant(
    pm: &dyn PropManagerInterface,
    prop_type: u32,
    pos: &[f32; 3],
    rotation: i32,
) -> Option<Rc<dyn OccupantInterface>> {
    pm.add_lot_prop_rc(prop_type, pos, rotation)
}

/// The concrete LotConfigObject behind the interface.
fn lot_object(o: &Rc<LotConfigObject>) -> &::av_networks::lot_configuration::LotConfigurationObject {
    o
}

/// Floor for connection node cells, computed as r = bits((v - 0.5) + 12582912.0) - 0x4b400000, plus 1 when (float)(r + 1) == v (ordered comparison).
pub fn floor_magic(v: f32) -> i32 {
    let b = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let r = b.wrapping_sub(0x4b40_0000);
    let r1 = b.wrapping_add(0xb4c0_0001u32.cast_signed());
    if v == r1.to_f32_lossy() { r1 } else { r }
}

/// The lot of a message's `Object` after the interface lookup (0xe818fced).
fn msg_lot(msg: &MessageRef) -> Option<Rc<dyn LotInterface>> {
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
}

/// The occupant of a message (`GetVoid1`), as in `aura_simulator.rs`.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

impl LotDeveloper {
    fn occupant_manager_rc(&self) -> Rc<dyn OccupantManagerInterface> {
        self.occupant_manager.borrow().clone().expect("+0x48 spOccupantManager null (the original crashes)")
    }
    fn flora_sim_rc(&self) -> Rc<dyn FloraSimulatorInterface> {
        self.flora_sim.borrow().clone().expect("+0x68 spFloraSim null (the original crashes)")
    }
    fn plumbing_sim_rc(&self) -> Rc<dyn PlumbingSimulatorInterface> {
        self.plumbing_sim.borrow().clone().expect("+0x50 spPlumbingSim null (the original crashes)")
    }

    /// Checks whether the lot has water and keeps its no-water counter. Adds [`PROP_NO_WATER_DAYS`] if missing.
    /// A lot in states 2..=4 needs water if its building purpose is 0. For other purposes it needs water when its developer and lot configuration exist and its growth stage (u8) is above the developer's water supply cap (u8).
    /// Unless the plumbing cheat is set, the cell's watered state at (x, z) is always checked. If neither the cheat nor a watered cell applies, the counter goes up, zot prop 5 (0x1c430000) is added to the building, and the result is false from 3 days on.
    /// Otherwise the counter is reset to 0, zot prop 5 is removed, and the result is true.
    pub fn test_water(&self, lot: &Rc<dyn LotInterface>, x: i32, z: i32) -> bool {
        let h = lot_holder(&**lot);
        let var = counter_variant(&*h, PROP_NO_WATER_DAYS);
        let count = variant_u32(&*var);
        let state = lot.get_state().0;
        let no_need = if state.wrapping_sub(2) < 3 {
            let bt = lot.get_building_type(false);
            let profile = self.bds().get_building_profile(bt.cast_unsigned());
            if profile.purpose == 0 {
                false
            } else {
                let dev = self.bds().get_developer(
                    BuildingOccupant_PurposeType(profile.purpose),
                    BuildingOccupant_WealthType(profile.wealth),
                );
                let cfg = lot.get_lot_configuration();
                match (dev, cfg) {
                    (Some(dev), Some(cfg)) => {
                        let stage = cfg.get_growth_stage().trunc::<u8>();
                        stage <= dev.get_water_supply_cap().trunc::<u8>()
                    }
                    _ => true,
                }
            }
        } else {
            true
        };
        let cheat = self.bds().cheat_ignore_plumbing();
        if !cheat && !(no_need | self.plumbing_sim_rc().is_cell_watered(x, z)) {
            let n = count.wrapping_add(1);
            var.set_val_uint32(n);
            self.add_building_zot_prop(lot, 0x1c43_0000, 5);
            if n > 2 {
                return false;
            }
        } else {
            var.set_val_uint32(0);
            self.remove_building_zot_prop_kind(lot, 5);
        }
        true
    }

    /// Returns the lot's next condition.
    /// State 4 (abandoned): condition 0 counts as 1. Once the day counter exceeds 0x118 (unsigned) and the condition is under 4, it steps by [`ABANDONED_CONDITION_STEP`] + 1.
    /// State 3: n = building wealth - occupant wealth. If condition - 1 > n or the day counter exceeds 0x118, occupancy under 0x120 adds 1. Otherwise, if condition - 1 > n, occupancy under 0x11c adds 1.
    /// Then with min(n, 2): 0 gives whether [`PROP_NO_POWER_DAYS`] is present (0 if the property is absent), a negative n keeps the condition, and otherwise the result is n + 1.
    /// Other states keep the condition.
    pub fn test_condition(&self, lot: &dyn LotInterface, _x: i32, _z: i32) -> i32 {
        let state = lot.get_state().0;
        let mut cond = lot.get_condition().0.cast_signed();
        if state == 4 {
            if cond == 0 {
                cond = 1;
            }
            let days = lot.get_days_since_last_state_change().cast_unsigned();
            if days > u32::from(self.state_change_days_limit()) && (cond.cast_unsigned()) < 4 {
                return ABANDONED_CONDITION_STEP[cond.wrap::<usize>()].wrapping_add(1);
            }
            return cond;
        }
        if state != 3 {
            return cond;
        }
        let bt = lot.get_building_type(false);
        let profile = self.bds().get_building_profile(bt.cast_unsigned());
        let wealth = lot.get_occupant_wealth().0.cast_signed();
        let mut n = (profile.wealth.cast_signed()).wrapping_sub(wealth);
        let c1 = cond.wrapping_sub(1);
        let check = c1 > n
            || lot.get_days_since_last_state_change().cast_unsigned() > u32::from(self.state_change_days_limit());
        if check {
            let occ = lot.get_occupancy();
            if self.occupancy_threshold_low() > occ || (c1 > n && self.occupancy_threshold_high() > occ) {
                n = n.wrapping_add(1);
            }
        }
        let m = if n < 3 { n } else { 2 };
        if m == 0 {
            let h = lot_holder(lot);
            let Some(p) = h.get_property(PROP_NO_POWER_DAYS) else { return 0 };
            return i32::from(variant_u32(&*p.get_property_value_mut()) != 0);
        }
        if m < 0 {
            return cond;
        }
        m + 1
    }

    /// Randomly demolishes or upgrades a lot. Draws a number from 0 to 99 and acts only on 0 to 8.
    /// Applies to a non-historical lot with a configuration, in state 3 or 4, whose configuration is not [`COFFEE_BAR_LOT_CONFIGURATION`], whose growth stage (u8) is 3 or below, and whose size matches the coffee bar's size.
    /// The lot is demolished, and if the coffee bar building type's profile size (as u16) can claim its construction resources, construction of a coffee bar starts on the lot and the lot is marked historical.
    pub fn test_coffee_bar(&self, lot: &Rc<dyn LotInterface>) {
        let state = lot.get_state().0;
        let cfg = lot.get_lot_configuration();
        let r = RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).random_uint32_uniform(100);
        if lot.is_historical() {
            return;
        }
        let Some(cfg) = cfg else { return };
        if state.wrapping_sub(3) > 1 || r > 8 {
            return;
        }
        if cfg.get_id().cast_unsigned() == COFFEE_BAR_LOT_CONFIGURATION {
            return;
        }
        if cfg.get_growth_stage().trunc::<u8>() > 3 {
            return;
        }
        let (mut sx, mut sz) = (0u8, 0u8);
        lot.get_size(&mut sx, &mut sz);
        let lcm = ctx().lot_configuration_manager();
        let Some(cc) = lcm.get_lot_configuration(COFFEE_BAR_LOT_CONFIGURATION) else { return };
        let (mut cx, mut cz) = (0u32, 0u32);
        cc.get_size(&mut cx, &mut cz);
        if cx != u32::from(sx) || cz != u32::from(sz) {
            return;
        }
        let list = vec![lot.clone()];
        let demolition = ctx().demolition();
        demolition.demolish_lots(true, &list, Demolition_PrivilegeType(0), 0x800, false, None, None, None);
        let profile = self.bds().get_building_profile(COFFEE_BAR_BUILDING_TYPE);
        if self.bds().claim_construction_resources(profile.word_8.trunc::<u16>()) {
            LotDeveloperInterface::start_construction(self, Some(lot), Some(&cc), COFFEE_BAR_BUILDING_TYPE, false);
            lot.set_historical(true);
        }
    }

    /// Daily visit of a lot. Refreshes its location and, with the road-access flag, its road access.
    /// Without a building type, lots past 30 days in residential zones 1..=3 or commercial zones 4..=6 run a travel test on a profile of purpose 1 or 3 when the flag is set. Zones 1..=6 with (x + z) & 3 == 0, and zones 7..=9 with (x | z) & 3 == 0, run the power test.
    /// Purpose 0 lots run the power test, then update their condition. Condition 0 becomes 1 unless powered, then a travel test runs. Condition 1 becomes 0 when powered, then a travel test runs. Conditions 5 and 6 become 0 and get a travel test if powered. Any other condition gets a travel test if powered.
    /// Other purposes run the desirability, power, water and travel tests. Any failure gives state 4. When the state changes, it is set with its reason and the result is true. Then the condition is set from [`test_condition`] and, with the coffee bar cheat and purpose 2, [`test_coffee_bar`] runs.
    /// Last, the business unit. If this lot leads one, its travel designates (when flagged) and travel populations are updated. Otherwise the travel population resets to the lot's own, and a livable lot without road access tries to join a unit.
    pub fn update_lot(&self, lot: &Rc<dyn LotInterface>) -> bool {
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        if self.update_road_access_pass() != 0 {
            lot.update_road_access();
        }
        let mut changed = false;
        let bt = lot.get_building_type(false);
        if bt == 0 {
            if self.new_day_pass() != 0 {
                if lot.get_days_since_last_state_change().cast_unsigned() >= 31 {
                    let zone = lot.get_zone_type().cast_unsigned();
                    let purpose = if zone.wrapping_sub(4) < 3 {
                        Some(3)
                    } else if zone.wrapping_sub(1) <= 2 {
                        Some(1)
                    } else {
                        None
                    };
                    if let Some(purpose) = purpose
                        && self.has_demand() != 0
                    {
                        let profile = BuildingOccupant_BuildingProfile {
                            purpose,
                            wealth: 0,
                            word_8: 0,
                            density: 0,
                            lookup_maps: Vec::new(),
                        };
                        self.test_travel(lot, &profile, x, z);
                    }
                }
                let zone = lot.get_zone_type().cast_unsigned();
                if zone <= 9 {
                    let mask = if (0xe >> zone) & 1 != 0 || (0x70 >> zone) & 1 != 0 {
                        Some(z.wrapping_add(x))
                    } else if (0x380 >> zone) & 1 != 0 {
                        Some(z | x)
                    } else {
                        None
                    };
                    if mask.is_some_and(|m| m.trailing_zeros() >= 2) {
                        self.test_power(lot, x, z);
                    }
                }
            }
        } else {
            let profile = self.bds().get_building_profile(bt.cast_unsigned());
            if profile.purpose == 0 {
                let power = self.test_power(lot, x, z);
                let cond = lot.get_condition().0;
                let travel = if cond.wrapping_sub(5) < 2 {
                    lot.set_condition(Lot_BuildingCondition(0));
                    power == 2
                } else if cond == 1 {
                    if power == 2 {
                        lot.set_condition(Lot_BuildingCondition(0));
                    }
                    power == 2
                } else if cond == 0 {
                    if power != 2 {
                        lot.set_condition(Lot_BuildingCondition(1));
                    }
                    power == 2
                } else {
                    power == 2
                };
                if travel {
                    self.test_travel(lot, &profile, x, z);
                }
            } else {
                let state = lot.get_state().0;
                let desirable = self.test_desirability(&**lot, x, z);
                let mut new_state = if desirable { state } else { 4 };
                let power = self.test_power(lot, x, z);
                if power == 0 {
                    new_state = 4;
                }
                let water = self.test_water(lot, x, z);
                let travel = self.test_travel(lot, &profile, x, z);
                if !travel || !water {
                    new_state = 4;
                }
                if new_state != state {
                    let r1 = if power != 0 { u32::from(!desirable) } else { 2 };
                    let r2 = if water { r1 } else { 3 };
                    let reason = if travel { r2 } else { 4 };
                    lot.set_state(
                        Lot_HabitationState(new_state),
                        BuildingOccupant_WealthType(0),
                        Lot_VacateReason(reason.cast_signed()),
                    );
                    changed = true;
                }
                let cond = self.test_condition(&**lot, x, z);
                lot.get_condition();
                lot.set_condition(Lot_BuildingCondition(cond.cast_unsigned()));
                if self.bds().cheat_coffee_bar() && profile.purpose == 2 {
                    self.test_coffee_bar(lot);
                }
            }
        }
        let leads = |unit: &Rc<dyn BusinessUnitInterface>| {
            unit.get_members().first().is_some_and(|m| std::ptr::addr_eq(Rc::as_ptr(m), Rc::as_ptr(lot)))
        };
        if let Some(unit) = lot.get_unit()
            && leads(&unit)
            && self.update_designates_pass() != 0
        {
            let mut u = Some(unit);
            LotDeveloperInterface::update_travel_designates(self, &mut u);
        }
        if let Some(unit) = lot.get_unit() {
            if leads(&unit) {
                LotDeveloperInterface::update_travel_populations(self, Some(&unit));
            }
            return changed;
        }
        lot.reset_travel_population();
        lot.add_travel_population(Some(lot));
        if lot.is_in_livable_state() && !lot.has_road_access() {
            self.pick_unit_to_join(lot);
        }
        changed
    }

    /// Starts or continues the daily pass over lots. A pass starts from state 0 or 3: the lot iterator is created or reset, and with no lots the result is true. Otherwise the counters reset, the network and business-unit "changed" flags become this pass's road-access and travel-designate flags (and are cleared), the day flag is set when the sim date is past the stored threshold, and the state becomes 1.
    /// In state 1 the pass continues. Other states return true.
    /// Under a 5 ms time limit, each call visits (lot count / 4) / 7 + 1 lots through [`update_lot`], and the state becomes 3 at the end of the list.
    /// Returns true once the quota is met, and false if time or lots run out first.
    pub fn do_daily_simulation(&self) -> bool {
        let lm = self.lot_manager_rc();
        match self.daily_state() {
            0 | 3 => {
                let missing = self.lot_iterator.borrow().is_none();
                if missing {
                    *self.lot_iterator.borrow_mut() = Some(lm.get_safe_lot_iterator());
                } else if let Some(it) = self.lot_iterator.borrow().as_ref() {
                    lot_iterator_reset(it);
                }
                if lm.get_lot_count() <= 0 {
                    return true;
                }
                self.set_lots_visited(0);
                // Both "changed" flags move into this pass's flags together and are cleared.
                self.set_update_road_access_pass(self.network_changed_flag());
                self.set_network_changed_flag(0);
                self.set_update_designates_pass(self.unit_changed_flag());
                self.set_unit_changed_flag(0);
                let date = ctx().simulator().get_sim_date_number();
                self.set_new_day_pass(u8::from(date.cast_unsigned() > self.sim_date_threshold().cast_unsigned()));
                self.set_daily_state(1);
            }
            1 => {}
            _ => return true,
        }
        let mut timer = VisitLotsTimer::start();
        let count = lm.get_lot_count();
        let ret;
        if count > 0 {
            let quota = ((count.cast_unsigned()) >> 2) / 7;
            if self.lots_visited() <= quota {
                loop {
                    if timer.out_of_time() {
                        break;
                    }
                    let next = {
                        let it = self.lot_iterator.borrow();
                        lot_iterator_next(it.as_ref().expect("+0x100 lot iterator"))
                    };
                    let Some(l) = next else {
                        self.set_daily_state(3);
                        break;
                    };
                    self.update_lot(&l);
                    let v = self.lots_visited();
                    self.set_lots_visited(v.wrapping_add(1));
                    if v >= quota {
                        break;
                    }
                }
            }
            if self.lots_visited() > quota {
                self.set_lots_visited(0);
                ret = true;
            } else {
                ret = false;
            }
        } else {
            self.set_daily_state(3);
            ret = true;
        }
        visit_lots_timer_drop(&mut timer);
        ret
    }

    /// Sets the building's lit state, then lights the lot at the centre of its bounding cells, using the integer midpoint. If there is no such lot, nothing more happens.
    /// Props on that lot's cells whose [`PROP_NIGHT_LIT`] is true are sent [`MSG_PROP_NIGHT_LIT`].
    pub fn light_building_and_props(&self, building: &dyn BuildingOccupantInterface, lit: bool) {
        building.set_lit(lit);
        let occ = building.as_occupant();
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occ.get_bounding_city_cells(&mut r);
        let lm = self.lot_manager_rc();
        let Some(lot) = lm.get_lot(r.x2.wrapping_add(r.x1) >> 1, r.y2.wrapping_add(r.y1) >> 1, false) else { return };
        lot.get_bounding_rect(&mut r);
        let (min, max) = ([r.x1, r.y1], [r.x2, r.y2]);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if self.occupant_manager_rc().get_occupants_by_standard_city_cells(
            &mut list,
            Some(&min),
            Some(&max),
            OCCUPANT_TYPE_PROP,
            u32::MAX,
        ) {
            for o in &list {
                let h = o.as_property_holder().expect("cISC4Occupant::AsPropertyHolder null (the original crashes)");
                if let Some(p) = h.get_property(PROP_NIGHT_LIT) {
                    if p.get_property_value_mut().as_bool_2() {
                        o.post_occupant_message(MSG_PROP_NIGHT_LIT, 0);
                    }
                }
            }
        }
    }

    /// The `buildings` deque entry at `i` (Read can leave a null one; the original dereferences
    /// it).
    fn building_at(&self, i: usize) -> Rc<dyn BuildingOccupantInterface> {
        self.buildings.borrow()[i]
            .clone()
            .expect("null cISC4BuildingOccupant in the +0xa8 deque (the original crashes)")
    }

    /// Advances the animation timer by ms. Once it passes 200 it resets to 0, and up to the per-tick building count of buildings from the iterator are lit, lit when the mode is 2.
    /// At the end of the deque the mode resets to 0. An empty deque's null iterator is index 0.
    pub fn do_animation_tick(&self, ms: u32) {
        let t = self.animation_tick_ms().wrapping_add(ms);
        self.set_animation_tick_ms(t);
        if t < 201 {
            return;
        }
        self.set_animation_tick_ms(0);
        let mut n = self.buildings_per_tick().cast_signed();
        let mode = self.night_change_mode();
        while n != 0 {
            let cur = self.buildings_cursor().unwrap_or(0);
            if cur == self.buildings.borrow().len() {
                self.set_night_change_mode(0);
                return;
            }
            n = n.wrapping_sub(1);
            let b = self.building_at(cur);
            self.set_buildings_cursor(Some(cur + 1));
            self.light_building_and_props(&*b, mode == 2);
        }
    }

    /// Adds a building occupant to the back of the building list, holding a reference, and sets its lit state from the lot's lit setting.
    /// The iterator keeps its distance from the start.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        let Some(b) = occ.as_building_occupant() else { return };
        let idx = self.buildings_cursor().unwrap_or(0);
        self.buildings.borrow_mut().push_back(Some(b.clone()));
        b.set_lit(self.buildings_lit());
        self.set_buildings_cursor(Some(idx));
    }

    /// Removes the building occupant's first entry from the list, dropping its reference.
    /// An iterator on the removed entry stays at the same index. Another iterator keeps its distance from the start, moving back one if it was past the removed entry.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        let Some(b) = occ.as_building_occupant() else { return };
        let mut d = self.buildings.borrow_mut();
        let Some(pos) =
            d.iter().position(|e| e.as_ref().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(&b))))
        else {
            return;
        };
        let cur = self.buildings_cursor().unwrap_or(0);
        let erased = framework::libcxx::deque_erase(&mut d, pos);
        if cur == pos {
            self.set_buildings_cursor(Some(pos));
        } else {
            self.set_buildings_cursor(Some(cur - usize::from(cur > pos)));
        }
        drop(d);
        drop(erased);
    }

    /// Lights every building in the list from the start, lit when the mode is 2 (night). Then the mode is cleared and the iterator returns to the start.
    pub fn switch_night_change_buildings(&self, mode: NightChangeMode) {
        self.set_buildings_cursor(Some(0));
        loop {
            let cur = self.buildings_cursor().unwrap_or(0);
            if cur == self.buildings.borrow().len() {
                break;
            }
            let b = self.building_at(cur);
            self.light_building_and_props(&*b, mode.0 == 2);
            self.set_buildings_cursor(Some(cur + 1));
        }
        self.set_night_change_mode(0);
        self.set_buildings_cursor(Some(0));
    }

    /// Creates a prop from the lot configuration object at `index`. Uses its position (computed from the origin) and picks a random ID from the configuration's ID array.
    /// A nonzero ID adds a lot prop with the object's rotation, tagged with the object's tag.
    pub fn select_and_create_lot_prop(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        index: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let lot = lot?;
        let cfg = lot.get_lot_configuration()?;
        let objs = cfg.get_lot_configuration_object_array();
        let obj = &objs[index as usize];
        let mut pos = [0.0f32; 3];
        let mut rotation = 0i32;
        LotDeveloperInterface::get_position_for_lot_configuration_object(
            self,
            Some(lot),
            Some(&cfg),
            obj,
            &mut pos,
            &mut rotation,
        );
        let mut ids: Vec<u32> = Vec::new();
        ctx().lot_configuration_manager().get_object_id_array(Some(&**obj), &mut ids);
        if ids.is_empty() {
            return None;
        }
        let i = RANDOM
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .random_uint32_uniform(ids.len().trunc::<u32>());
        let t = ids[i as usize];
        if t == 0 {
            return None;
        }
        let occ = add_lot_prop_occupant(&*self.prop_manager_rc(), t, &pos, rotation);
        if let Some(o) = &occ {
            o.set_lot_tag(lot_object(obj).object_id);
        }
        occ
    }

    /// Adds a lot prop for each configuration object of kind 1 whose flag bit 0 is clear.
    pub fn add_lot_props(&self, lot: &Rc<dyn LotInterface>, cfg: &dyn LotConfigurationInterface, _b: bool) {
        let objs = cfg.get_lot_configuration_object_array();
        let n = objs.len().trunc::<i32>();
        for i in 0..n.max(0) {
            let o = lot_object(&objs[i.wrap::<usize>()]);
            if o.kind == 1 && o.flags_1 & 1 == 0 {
                self.select_and_create_lot_prop(Some(lot), i.cast_unsigned());
            }
        }
    }

    /// Picks a flora type. A random entry of `ids` is used if it is valid.
    /// Otherwise, from the family's types (collected into a hash set with max load factor 1), a random entry is chosen when the lookup result is nonzero and the set is non-empty. The entry is the n-th in the set's iteration order, with n random in the set's size.
    /// Otherwise the result is 0.
    pub fn pick_flora_type_for_lot(&self, ids: &[u32], _pos: &[f32; 3]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let i = RANDOM
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .random_uint32_uniform(ids.len().trunc::<u32>());
        let t = ids[i as usize];
        let flora = self.flora_sim_rc();
        if flora.is_flora_type_valid(t) {
            return t;
        }
        let mut set: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
        if flora.get_flora_types_by_family(&mut set, t) != 0 && !set.is_empty() {
            let n = RANDOM
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .random_uint32_uniform(set.len().trunc::<u32>());
            return *set.iter().nth(n as usize).expect("n < size");
        }
        0
    }

    /// For each configuration object of kind 4, picks a flora type from its IDs, adds a new flora occupant at its position, and tags it with the object's tag.
    pub fn add_lot_flora(&self, lot: &Rc<dyn LotInterface>, cfg: &Rc<dyn LotConfigurationInterface>, _b: bool) {
        let objs = cfg.get_lot_configuration_object_array();
        let n = objs.len().trunc::<i32>();
        for i in 0..n.max(0) {
            let obj = &objs[i.wrap::<usize>()];
            let o = lot_object(obj);
            if o.kind != 4 {
                continue;
            }
            let mut pos = [0.0f32; 3];
            let mut rotation = 0i32;
            LotDeveloperInterface::get_position_for_lot_configuration_object(
                self,
                Some(lot),
                Some(cfg),
                obj,
                &mut pos,
                &mut rotation,
            );
            let t = self.pick_flora_type_for_lot(&o.ids, &pos);
            if t != 0
                && let Some(f) = self.flora_sim_rc().add_new_flora_occupant_at(t, &mut pos, false)
            {
                f.set_lot_tag(o.object_id);
            }
        }
    }

    /// For each configuration object of kind 7 with at least 3 IDs, creates a connection node at its position's cell. The cell is found by flooring x and z, scaled by 0.0625.
    /// The node's type comes from ID 0. Its parts are ID 1 and ID 2 rotated left by 8 times the rotation bits, ID 3 or 0, and the rotation as u8.
    /// Then the lot's nodes are auto-connected and the list is released. A node that fails to create is not listed.
    pub fn add_network_connection_nodes(
        &self,
        lot: &Rc<dyn LotInterface>,
        cfg: &Rc<dyn LotConfigurationInterface>,
        _b: bool,
    ) {
        let objs = cfg.get_lot_configuration_object_array();
        let mut nodes: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let n = objs.len().trunc::<i32>();
        for i in 0..n.max(0) {
            let obj = &objs[i.wrap::<usize>()];
            let o = lot_object(obj);
            if o.kind != 7 {
                continue;
            }
            let mut pos = [0.0f32; 3];
            let mut rotation = 0i32;
            LotDeveloperInterface::get_position_for_lot_configuration_object(
                self,
                Some(lot),
                Some(cfg),
                obj,
                &mut pos,
                &mut rotation,
            );
            let x = floor_magic(pos[0] * 0.0625f32);
            let z = floor_magic(pos[2] * 0.0625f32);
            if o.ids.len() < 3 {
                continue;
            }
            let ty = o.ids[0];
            let (mut a, mut b) = (o.ids[1], o.ids[2]);
            if rotation != 0 {
                let s = (rotation.cast_unsigned()).wrapping_shl(3);
                let back = 32u32.wrapping_sub(s);
                a = a.wrapping_shl(s).wrapping_add(a.wrapping_shr(back));
                b = b.wrapping_shl(s).wrapping_add(b.wrapping_shr(back));
            }
            let c = if o.ids.len() >= 4 { o.ids[3] } else { 0 };
            let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager null (the original crashes)");
            let mut node: Option<Rc<dyn OccupantInterface>> = None;
            nm.create_connection_node(
                &mut node,
                NetworkManager_eNetworkType(ty),
                &GridPoint { x, y: z },
                a,
                b,
                c,
                rotation.trunc::<u8>(),
            );
            if let Some(nd) = node {
                nodes.push(nd);
            }
        }
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager null (the original crashes)");
        nm.autoconnect_lot_nodes(Some(lot), &nodes);
        self.occupant_manager_rc().release_occupant_list(&mut nodes);
    }

    /// For each lot in the rect, uses its cell. Empty lots use their location; for buildings it is the bounding-box centre over twice the cell width and height, truncated.
    /// The lot counts as powered when power is cheated off or the cell is powered. A change in power state is stored and moves the condition: to 1 when unpowered, to 0 when powered.
    /// If powered or not needing power, zot prop 4 is removed. Otherwise a building gets zot prop 4 added (0x0fd10000). An empty lot in zones 1..=6 gets it when (x + z) & 3 == 0, and in zones 7..=9 when (x | z) & 3 == 0.
    pub fn do_power_changed(&self, rect: &GridRect<i32>) {
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        self.lot_manager_rc().get_lots_in_cell_rect(&mut lots, rect.x1, rect.y1, rect.x2, rect.y2, true);
        for lot in &lots {
            let building = lot.get_building();
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            let (x, z) = match &building {
                None => {
                    let (mut x, mut z) = (0i32, 0i32);
                    lot.get_location(&mut x, &mut z);
                    (x, z)
                }
                Some(b) => {
                    let occ = b.as_occupant();
                    let mut min = [1.0f32, 1.0, 1.0];
                    let mut max = [0.0f32; 3];
                    occ.get_bounding_box(&mut min, &mut max);
                    let city = self.city_rc();
                    let wx = city.cell_width_x();
                    let x = cvttss2si((min[0] + max[0]) / (wx + wx));
                    let wz = city.cell_width_z();
                    let z = cvttss2si((min[2] + max[2]) / (wz + wz));
                    (x, z)
                }
            };
            let powered = if self.bds().cheat_ignore_power() { true } else { self.power_sim_rc().is_powered(x, z) };
            if lot.get_has_power() != powered {
                lot.set_has_power(powered);
                let cond = lot.get_condition().0;
                if !powered {
                    if cond == 0 {
                        lot.set_condition(Lot_BuildingCondition(1));
                    }
                } else if cond == 1 {
                    lot.set_condition(Lot_BuildingCondition(0));
                }
            }
            let needs = if building.is_none() { true } else { lot.get_needs_power() };
            if powered || !needs {
                self.remove_building_zot_prop_kind(lot, 4);
            } else if building.is_none() {
                let zone = lot.get_zone_type().cast_unsigned();
                if zone <= 9 {
                    let m = if (0xe >> zone) & 1 != 0 || (0x70 >> zone) & 1 != 0 {
                        Some(z.wrapping_add(x))
                    } else if (0x380 >> zone) & 1 != 0 {
                        Some(z | x)
                    } else {
                        None
                    };
                    if m.is_some_and(|m| m.trailing_zeros() >= 2) {
                        self.add_building_zot_prop(lot, 0x0fd1_0000, 4);
                    }
                }
            } else {
                self.add_building_zot_prop(lot, 0x0fd1_0000, 4);
            }
        }
    }

    /// Removes the lot's props from the prop manager, and resets the lot's zot kind property to 0 if present.
    pub fn remove_lot_props(&self, lot: &Rc<dyn LotInterface>) {
        self.prop_manager_rc().remove_lot_props(Some(lot));
        let h = lot_holder(&**lot);
        if let Some(p) = h.get_property(PROP_LOT_ZOT_KIND) {
            p.get_property_value_mut().set_val_uint32(0);
        }
    }

    /// Collects the network occupants on the lot's cells. Those without [`NETWORK_FLAG_CONNECTION_NODE`] are released from the list. The rest are destroyed and the list is released.
    pub fn remove_network_connection_nodes(&self, lot: &dyn LotInterface) {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let (min, max) = ([r.x1, r.y1], [r.x2, r.y2]);
        let om = self.occupant_manager_rc();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_standard_city_cells(&mut list, Some(&min), Some(&max), OCCUPANT_TYPE_NETWORK, u32::MAX) {
            list.retain(|o| {
                let no =
                    o.as_network_occupant().expect("InterfaceLookup cSC4NetworkOccupant failed (the original crashes)");
                no.has_network_flag(NETWORK_FLAG_CONNECTION_NODE)
            });
            ::av_lib::sl_accessor::network_manager()
                .expect("SL::NetworkManager null (the original crashes)")
                .destroy_network_occupants(&list);
            om.release_occupant_list(&mut list);
        }
    }

    /// Sets the lot state with reason 0, then repeatedly takes its first building and removes the building's props, its foundation (if a foundation is given), and the occupant with the given flags.
    /// Finally removes the lot's building zot prop.
    pub fn clear_lot_buildings(
        &self,
        lot: &Rc<dyn LotInterface>,
        state: Lot_HabitationState,
        foundation: bool,
        flags: u32,
    ) {
        let mut b = LotDeveloperInterface::get_first_building(self, Some(lot));
        lot.set_state(state, BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        while let Some(bo) = b {
            let occ = bo.as_occupant();
            self.prop_manager_rc().remove_building_props(Some(&occ));
            if foundation {
                LotDeveloperInterface::remove_building_foundation(self, Some(&occ));
            }
            self.occupant_manager_rc().remove_occupant(Some(&occ), true, flags);
            drop(bo);
            b = LotDeveloperInterface::get_first_building(self, Some(lot));
        }
        LotDeveloperInterface::remove_building_zot_prop(self, Some(lot));
    }

    /// Updates the foundation of each surrounding lot (within radius 15) whose flags have bit 0 or 1 set.
    pub fn update_surrounding_lot_foundations(&self, lot: &Rc<dyn LotInterface>) {
        let mut list: Vec<Rc<dyn LotInterface>> = Vec::new();
        self.lot_manager_rc().get_lots_surrounding_lot(Some(lot), &mut list, 15);
        for l in &list {
            if l.get_flags() & 3 != 0 {
                LotDeveloperInterface::update_lot_foundation(self, Some(l));
            }
        }
    }

    /// Gets the lot's location, removes its retaining-wall occupant, removes the lot foundation at that location, and updates the surrounding foundations and retaining walls.
    /// Then unlocks the vertices, sets state 1, building type 0, no configuration, and sets the empty lot base texture.
    pub fn clear_lot(&self, lot: &Rc<dyn LotInterface>) {
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        add_retaining_wall_occupant(lot, false);
        LotDeveloperInterface::remove_lot_foundation(self, x, z);
        self.update_surrounding_lot_foundations(lot);
        update_surrounding_retaining_walls(lot);
        lot.set_vertices_are_locked(false);
        lot.set_state(Lot_HabitationState(1), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        lot.set_building_type(0);
        lot.set_lot_configuration(None);
        LotDeveloperInterface::set_empty_lot_base_texture(self, Some(lot));
    }

    /// Handles a message and returns true unless noted otherwise.
    /// 0x278e6003 reads Data1, Data2 and Data4.
    /// 0xe8bda2e7 with Data2 3 or 4: finds the lot from the unknown's cell. If it has a configuration and the same size, it gets a normal base texture with that configuration. For Data1 2 and Data2 3, lot props, flora and network connection nodes are also added.
    /// 0x66956814 runs the daily simulation. 0x8a07ae00 runs the power change over Data1..4.
    /// 0x86ad10ee returns false when night mode is unset. Otherwise it runs the animation tick with Data2 / 1000.
    /// 0x99ef1142 and 0x99ef1143: a building (Data3 0x278128a0) is inserted or removed. A network occupant (0xc772bf98) sets two flags.
    /// 0x26d31ec4 sets the threshold to the sim date + 31. 0x69247dc7 sets the day flag to demand(0x2000, 0x20000) > 0.
    /// 0xe99b3d4d: for the lot at the unknown's cell, in state 3 or 4, sets a normal base texture with its configuration.
    /// 0x44778234 with Data2 1 (night) or 0 (day): if the clock is already in that visual mode, switches the night-change buildings (1 or 2) and posts [`MSG_NIGHT_CHANGE_DONE`]. Otherwise it sets the mode to 1 or 2, shuffles the list, and resets the iterator to the start.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::TerrainEditA(_) => {
                msg.get_data(1);
                msg.get_data(2);
                msg.get_data(4);
                true
            }
            msg::LotStateChanged(_) => {
                let d1 =
                    <msg::LotStateChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().old_state;
                let d2 = <msg::LotStateChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().data2;
                let v8 = d2.wrapping_sub(3);
                let full = (d1 ^ 2) | (d2 ^ 3) == 0;
                if (v8 < 2 || full)
                    && let Some(src) = msg_lot(msg)
                {
                    let (mut x, mut z) = (0i32, 0i32);
                    src.get_location(&mut x, &mut z);
                    let (mut sx, mut sz) = (0u8, 0u8);
                    src.get_size(&mut sx, &mut sz);
                    if let Some(l) = self.lot_manager_rc().get_lot(x, z, true)
                        && let Some(cfg) = l.get_lot_configuration()
                    {
                        let (mut lx, mut lz) = (0u8, 0u8);
                        l.get_size(&mut lx, &mut lz);
                        if sx == lx && sz == lz {
                            if v8 <= 1 {
                                LotDeveloperInterface::set_normal_lot_base_texture(self, Some(&l), Some(&cfg), true);
                            }
                            if full {
                                self.add_lot_props(&l, &*cfg, false);
                                self.add_lot_flora(&l, &cfg, false);
                                self.add_network_connection_nodes(&l, &cfg, false);
                            }
                        }
                    }
                }
                true
            }
            msg::Daily(_) => self.do_daily_simulation(),
            msg::PoweredLotsChanged(_) => {
                let r = GridRect {
                    x1: <msg::PoweredLotsChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().x0,
                    y1: <msg::PoweredLotsChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().z0,
                    x2: <msg::PoweredLotsChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().x1,
                    y2: <msg::PoweredLotsChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().z1,
                };
                self.do_power_changed(&r);
                true
            }
            msg::AnimationTick(_) => {
                if self.night_change_mode() == 0 {
                    return false;
                }
                self.do_animation_tick((msg.get_data(2) / 1000).trunc::<u32>());
                true
            }
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let t = msg.get_type();
                let kind = msg.get_data(3).trunc::<u32>();
                if kind == OCCUPANT_TYPE_BUILDING {
                    let occ = msg_occupant(msg).expect("GetVoid1 null (the original does not test)");
                    if t == 0x99ef_1142 {
                        self.do_occupant_inserted(&occ);
                    } else {
                        self.do_occupant_removed(&occ);
                    }
                } else if kind == OCCUPANT_TYPE_NETWORK {
                    self.set_network_changed_flag(1);
                    self.set_unit_changed_flag(1);
                }
                true
            }
            msg::AdvisorSystemB(_) => {
                let date = ctx().simulator().get_sim_date_number();
                self.set_sim_date_threshold(date.wrapping_add(31));
                true
            }
            msg::ViewDirty(_) => {
                let demand =
                    ctx().demand_sim().get_demand(0x2000, 0x20000).expect("GetDemand null (the original crashes)");
                self.set_has_demand(u8::from(demand.query_demand_value() > 0.0f32));
                true
            }
            msg::LotConditionChanged(_) => {
                let Some(src) = msg_lot(msg) else { return true };
                let (mut x, mut z) = (0i32, 0i32);
                src.get_location(&mut x, &mut z);
                if let Some(l) = self.lot_manager_rc().get_lot(x, z, true)
                    && l.get_state().0.wrapping_sub(3) <= 1
                {
                    let cfg = l.get_lot_configuration();
                    LotDeveloperInterface::set_normal_lot_base_texture(self, Some(&l), cfg.as_ref(), true);
                }
                true
            }
            msg::DayNight(_) => {
                let (mode, flag) = match msg.get_data(2) {
                    1 => (1u32, 1u8),
                    0 => (2u32, 2u8),
                    _ => return true,
                };
                let clock = sp_24_hour_clock().expect("SL::sp24HourClock null (the original crashes)");
                if clock.get_visual_time_mode().0 == mode {
                    self.switch_night_change_buildings(NightChangeMode(mode));
                    let m: MessageRef = framework::message2::StandardMessage::with_type(MSG_NIGHT_CHANGE_DONE);
                    self.ms2.borrow().clone().expect("+0x20 spMS2 null (the original crashes)").message_post(&m, false);
                    return true;
                }
                self.set_night_change_mode(flag);
                framework::libcxx::random_shuffle_deque(&mut self.buildings.borrow_mut());
                self.set_buildings_cursor(Some(0));
                true
            }
            _ => true,
        })
    }
}

// ---- R-O0-06c: foundations, construction, demolition and rubble ----

/// Occupant type ID for foundations.
pub const OCCUPANT_TYPE_FOUNDATION: u32 = 0x68fd_0c69;
/// Rubble prop IDs. The last one appears twice.
pub const PROP_ID_RUBBLE: [u32; 6] = [0x1dcf_0000, 0x1dd0_0000, 0x1dd1_0000, 0x1dd2_0000, 0x1dd3_0000, 0x1dd3_0000];
/// Corner rubble (burnt) prop IDs.
pub const PROP_ID_CORNER_RUBBLE_BURNT: [u32; 2] = [0x1c48_0000, 0x1c46_0000];
/// Middle rubble (burnt) prop IDs.
pub const PROP_ID_MIDDLE_RUBBLE_BURNT: [u32; 2] = [0x1c47_0000, 0x1c49_0000];
/// Explosion decal texture key: the u64 gives the type and group. The instance is [`EXPLODE_DECAL_INSTANCE_BURNT`] when burnt, else [`EXPLODE_DECAL_INSTANCE`].
pub const EXPLODE_DECAL_TYPE: u32 = 0x7ab5_0e44;
pub const EXPLODE_DECAL_GROUP: u32 = 0x1abe_787d;
pub const EXPLODE_DECAL_INSTANCE_BURNT: u32 = 0x49c8_0ec7;
pub const EXPLODE_DECAL_INSTANCE: u32 = 0x2a2e_f55d;
/// The CLSID `StartConstruction` asks COM for (-1451257698), with `IID_ISC4_CONSTRUCTION_OCCUPANT`.
pub const CLSID_CONSTRUCTION_OCCUPANT: u32 = 0xa97f_909e;
/// `EndDemolishLot` deletes the lot of these zone types (bits of 38913: 0, 11, 12 and 15).
pub const END_DEMOLISH_DELETE_ZONES: u32 = 0x9801;

/// Uniform random u32 for `n` from the shared generator [`RANDOM`].
fn s_random_u32(n: u32) -> u32 {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).random_uint32_uniform(n)
}

/// Gaussian-distributed random f64 over the range from `a` to `b`, from the shared generator [`RANDOM`].
fn s_random_gaussian(a: f64, b: f64) -> f64 {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).random_double_range_gaussian(a, b)
}

use framework::cast::*;
use framework::x86::cvttsd2si;

/// Creates a burnt-building prop occupant for the building. Sets its bounds from the building, flags its occupant with 64, and initializes it.
fn new_burnt_building_prop(building: &Rc<dyn OccupantInterface>) -> Rc<dyn OccupantInterface> {
    let b = ::av_lib::prop_occupant::BurntBuildingObject::new();
    b.burnt.set_bounds_from_occupant(&**building);
    OccupantInterface::set_flag(&*b, 64);
    b.burnt.init(&*b);
    b as Rc<dyn OccupantInterface>
}

/// Creates a terrain decal prop occupant. Sets its texture from the key and size, opacity 0.7, and its position. Flags its occupant with 64 and initializes it.
fn new_terrain_decal_prop(
    type_id: u32,
    group: u32,
    instance: u32,
    size: f32,
    pos: &[f32; 3],
) -> Rc<dyn OccupantInterface> {
    let d = ::av_lib::prop_occupant::TerrainDecalObject::new();
    OccupantInterface::init(&*d);
    let key = PersistResourceKey { type_id, group_id: group, instance_id: instance };
    PropOccupantTerrainDecalInterface::set_decal_texture(&*d, &key, size);
    PropOccupantTerrainDecalInterface::set_opacity(&*d, 0.7f32);
    OccupantInterface::set_position(&*d, pos);
    OccupantInterface::set_flag(&*d, 64);
    d as Rc<dyn OccupantInterface>
}

/// Builds the construction occupant directly rather than through the component factory. The factory would produce the same object, and the returned Rc holds the reference.
fn create_construction_occupant() -> Rc<dyn ConstructionOccupantInterface> {
    ::av_lib::construction_occupant::ConstructionOccupant::new() as Rc<dyn ConstructionOccupantInterface>
}

/// Facing half of the pick: a = corners[facing], b = corners[(facing + 1) % 4], result |a - b| * 0.5 + min(a, b) (`a < b` picks).
pub fn corner_pick_altitude(facing: i32, corners: &[f32; 4]) -> f32 {
    let a = corners[facing.wrap::<usize>()];
    let b = corners[(facing.wrapping_add(1) % 4).wrap::<usize>()];
    let diff = if a < b { b - a } else { a - b };
    let lo = if a < b { a } else { b };
    diff * 0.5 + lo
}

fn empty_rect() -> GridRect<i32> {
    GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }
}

impl LotDeveloper {
    fn demolition_rc(&self) -> Rc<dyn DemolitionInterface> {
        self.demolition.borrow().clone().expect("+0x38 spDemolition null (the original crashes)")
    }
    fn terrain_rc(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("+0x70 spTerrain null (the original crashes)")
    }

    /// Scatters rubble props over a box with extent w by h in x and z. The count is n = (int)(w * h * 0.0078125) computed in double; below -3 nothing is placed, otherwise steps 0..=n+3 run.
    /// Steps 0..3 are corners (max x for 0 and 3, max z for 0 and 1). They are skipped when w or h is below 10, and also when sRandom(2) == 0.
    /// When w and h are both above 12, k = sRandom(burnt ? 2 : 6) picks the prop. k != 0 keeps the step as the orientation; otherwise k = 0 and the orientation is (step + 2) % 4.
    /// The corner prop is `kPropID_CornerRubbleBurnt`[k] when burnt, else `kPropID_Rubble`[k].
    /// Other steps take a random orientation (sRandom(4)), a prop from `kPropID_Rubble`[sRandom(6)] or `kPropID_MiddleRubbleBurnt`[sRandom(2)], and x, z from a Gaussian over the range. y is min's.
    pub fn add_lot_rubble_props(&self, lot: &Rc<dyn LotInterface>, min: &[f32; 3], max: &[f32; 3], burnt: bool) {
        let w = max[0] - min[0];
        let h = max[2] - min[2];
        let small = (w < 10.0) || (h < 10.0);
        let large = (w > 12.0) && (h > 12.0);
        let n = cvttsd2si(f64::from(w * h) * 0.0078125);
        if n < -3 {
            return;
        }
        let last = n.wrapping_add(3);
        let mut pos = [0.0f32, min[1], 0.0];
        let mut i: i32 = 0;
        loop {
            let mut prop: Option<(u32, i32)> = None;
            if (i.cast_unsigned()) <= 3 {
                if !small && s_random_u32(2) != 0 {
                    let (k, rotation) = if large {
                        let k = s_random_u32(if burnt { 2 } else { 6 }) as usize;
                        if k == 0 { (0, (i + 2) % 4) } else { (k, i) }
                    } else {
                        (0usize, (i + 2) % 4)
                    };
                    let t = if burnt { PROP_ID_CORNER_RUBBLE_BURNT[k] } else { PROP_ID_RUBBLE[k] };
                    pos[0] = if i == 0 || i == 3 { max[0] } else { min[0] };
                    pos[2] = if i < 2 { max[2] } else { min[2] };
                    prop = Some((t, rotation));
                }
            } else {
                let rotation = s_random_u32(4).cast_signed();
                let t = if burnt {
                    PROP_ID_MIDDLE_RUBBLE_BURNT[s_random_u32(2) as usize]
                } else {
                    PROP_ID_RUBBLE[s_random_u32(6) as usize]
                };
                pos[0] = s_random_gaussian(f64::from(min[0]), f64::from(max[0])).to_f32_lossy();
                pos[2] = s_random_gaussian(f64::from(min[2]), f64::from(max[2])).to_f32_lossy();
                prop = Some((t, rotation));
            }
            if let Some((t, rotation)) = prop
                && t != 0
            {
                self.place_rubble_prop(lot, t, rotation, &mut pos, min, max);
            }
            let more = i < last;
            i = i.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Creates a prop from the prop manager. If its occupant initialises, it sets flag 64, orientation and position, pulls the bounding box back inside [min, max] in x and z (min side first), sets the position again and adds it as a lot prop.
    /// The prop is released either way.
    fn place_rubble_prop(
        &self,
        lot: &Rc<dyn LotInterface>,
        prop_type: u32,
        rotation: i32,
        pos: &mut [f32; 3],
        min: &[f32; 3],
        max: &[f32; 3],
    ) {
        let pm = ctx().prop_manager();
        let mut prop: Option<Rc<dyn PropOccupantInterface>> = None;
        if !pm.create_prop(prop_type, &mut prop) {
            return;
        }
        let prop = prop.expect("CreateProp true without the prop (the original crashes)");
        let occ = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant null (the original crashes)");
        if occ.init() {
            occ.set_flag(64);
            prop.set_orientation(rotation);
            occ.set_position(pos);
            let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
            occ.get_bounding_box(&mut lo, &mut hi);
            if min[0] > lo[0] {
                pos[0] += min[0] - lo[0];
            } else if hi[0] > max[0] {
                pos[0] += max[0] - hi[0];
            }
            if min[2] > lo[2] {
                pos[2] += min[2] - lo[2];
            } else if hi[2] > max[2] {
                pos[2] += max[2] - hi[2];
            }
            occ.set_position(pos);
            pm.add_lot_prop_occupant(Some(lot), Some(&occ));
        }
    }

    /// Demolishes every occupant the blocking filter keeps inside the box from (x1 * 16 + 0.5, 0, z1 * 16 + 0.5) to ((x2 * 16 + 16) - 0.5, 32 + the rect's highest altitude, (z2 * 16 + 16) - 0.5), via the demolition service with immediate effect.
    /// The last three parameters are not used.
    pub fn clear_lot_blocking_objects(
        &self,
        lot: &dyn LotInterface,
        _cfg: Option<&Rc<dyn LotConfigurationInterface>>,
        _building_type: u32,
        _foundation: bool,
    ) {
        let mut r = empty_rect();
        lot.get_bounding_rect(&mut r);
        let hi = LotDeveloperInterface::get_lowest_or_highest_area_altitude_by_int_rect(self, &r, false, true);
        let min = [(r.x1 << 4).to_f32_lossy() + 0.5, 0.0, (r.y1 << 4).to_f32_lossy() + 0.5];
        let max = [
            (r.x2 << 4).wrapping_add(16).to_f32_lossy() + -0.5,
            32.0 + hi,
            -0.5 + (r.y2 << 4).wrapping_add(16).to_f32_lossy(),
        ];
        let filter = self.blocking_lot_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        self.occupant_manager_rc().get_occupants_by_b_box_filter(
            &mut list,
            Some(&min),
            Some(&max),
            filter.as_ref(),
            u32::MAX,
        );
        let dem = self.demolition_rc();
        for occ in &list {
            dem.demolish_occupant(true, Some(occ), Demolition_PrivilegeType(0), 1, None, false, None);
        }
    }

    /// The building half of `StartConstruction` and `ChangeBuilding`: `GetOccupantSlope` above
    /// the limit tries `AttemptAreaLevelling` on `GetOccupantCellCoverage` to the limit (the last
    /// float), measures again when it levelled, and still above the limit adds
    /// AddBuildingFoundation(building, cfg).
    fn level_or_found_building(
        &self,
        lot: &Rc<dyn LotInterface>,
        b: &Rc<dyn BuildingOccupantInterface>,
        cfg: Option<&Rc<dyn LotConfigurationInterface>>,
        water: bool,
    ) {
        let mut slope = LotDeveloperInterface::get_occupant_slope(self, Some(&b.as_occupant()), water);
        if slope > self.foundation_slope_limit() {
            let mut r = empty_rect();
            LotDeveloperInterface::get_occupant_cell_coverage(self, Some(&b.as_occupant()), &mut r);
            if LotDeveloperInterface::attempt_area_levelling(
                self,
                &r,
                self.foundation_slope_limit(),
                true,
                water,
                self.max_levelling_slope(),
                Some(lot),
            ) {
                slope = LotDeveloperInterface::get_occupant_slope(self, Some(&b.as_occupant()), water);
            }
            if slope > self.foundation_slope_limit() {
                LotDeveloperInterface::add_building_foundation_by_configuration(self, Some(b), cfg);
            }
        }
    }

    /// With purpose != 5 and the lot's flag set, a rect of at least 2 by 2 has its internal vertices levelled (negative altitude means the average), with the water flag passed through.
    /// If the lot's slope is above 300 and above the configuration's maximum slope before foundation, levelling is attempted (purpose != 5 and flag set). If it is still above, a foundation is added. Returns true when one was added.
    fn level_or_found_lot(
        &self,
        lot: &Rc<dyn LotInterface>,
        cfg: &Rc<dyn LotConfigurationInterface>,
        purpose: u32,
        water: bool,
    ) -> bool {
        if purpose != 5 && self.level_internal_vertices_enabled() {
            let mut r = empty_rect();
            lot.get_bounding_rect(&mut r);
            if r.x2.wrapping_sub(r.x1) >= 2 && r.y2.wrapping_sub(r.y1) >= 2 {
                LotDeveloperInterface::level_area_internal_vertices(self, &r, -1.0, water, false, Some(lot));
            }
        }
        let mut slope = LotDeveloperInterface::get_lot_slope(self, Some(lot), water);
        if !(slope > self.foundation_slope_limit()) {
            return false;
        }
        let max_slope = cfg.get_maximum_slope_before_foundation();
        if !(slope > max_slope) {
            return false;
        }
        if purpose != 5 && self.level_building_lot_enabled() {
            let mut r = empty_rect();
            lot.get_bounding_rect(&mut r);
            if LotDeveloperInterface::attempt_area_levelling(
                self,
                &r,
                max_slope,
                true,
                water,
                self.max_levelling_slope(),
                Some(lot),
            ) {
                slope = LotDeveloperInterface::get_lot_slope(self, Some(lot), water);
            }
        }
        slope > max_slope
            && LotDeveloperInterface::add_lot_foundation_by_configuration(self, Some(lot), Some(cfg), false, true, true)
    }

    /// For each lot occupant: network occupants are only queried and released. Buildings, occupants of type 0x74758926 and props take the y of their configuration object's position, or the terrain altitude at x, z if there is none.
    /// If that y is more than 0.1 away, the position is set and the occupant is moved. A moved building lacking a required foundation gets one added using the lot's configuration. Returns 0.
    pub fn update_lot_object_altitudes(&self, lot: &Rc<dyn LotInterface>) -> i32 {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        lot.get_lot_occupants(&mut list);
        for occ in &list {
            let t = occ.get_type();
            match t {
                OCCUPANT_TYPE_NETWORK => {
                    let _ = occ.as_network_occupant();
                }
                OCCUPANT_TYPE_BUILDING | BLOCKING_LOT_OCCUPANT_TYPE | OCCUPANT_TYPE_PROP => {
                    let mut p = [0.0f32; 3];
                    occ.get_position(&mut p);
                    let cfg = lot.get_lot_configuration();
                    let alt = match lot.get_lot_configuration_object(Some(occ)) {
                        None => self.terrain_rc().get_altitude(p[0], p[2]),
                        Some(obj) => {
                            let mut q = [0.0f32; 3];
                            let mut facing = 0i32;
                            LotDeveloperInterface::get_position_for_lot_configuration_object(
                                self,
                                Some(lot),
                                cfg.as_ref(),
                                &obj,
                                &mut q,
                                &mut facing,
                            );
                            q[1]
                        }
                    };
                    if (p[1] - alt).abs() > 0.1 {
                        p[1] = alt;
                        occ.set_position(&p);
                        self.occupant_manager_rc().move_occupant(Some(occ), true);
                        if t == OCCUPANT_TYPE_BUILDING
                            && LotDeveloperInterface::get_foundation_by_occupant(self, Some(occ)).is_none()
                            && LotDeveloperInterface::is_lot_object_foundation_required_occupant(self, Some(occ))
                            && let Some(b) = occ.as_building_occupant()
                        {
                            LotDeveloperInterface::add_building_foundation_by_configuration(
                                self,
                                Some(&b),
                                cfg.as_ref(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        0
    }

    /// The foundation loop of GetFoundationByStandardCityCell/GetFoundationByPosition: the first
    /// occupant whose `FoundationOccupantInterface` (the interface lookup 0xc8fce101) has `GetUsage` ==
    /// `usage`.
    fn foundation_with_usage(
        list: &[Rc<dyn OccupantInterface>],
        usage: i32,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        let mut found = None;
        for occ in list {
            if found.is_none()
                && let Some(f) = occ.as_foundation_occupant()
                && f.get_usage() == usage
            {
                found = Some(f);
            }
        }
        found
    }

    /// The rect's lowest altitude, lowered to the altitude of each surrounding lot with flag bit 0 or 1.
    /// The loop is skipped when the surrounding-lot query returns 0; the lookup here returns nothing, so the list is empty.
    pub fn get_lot_foundation_bottom_altitude(&self, lot: &Rc<dyn LotInterface>) -> f32 {
        let mut r = empty_rect();
        lot.get_bounding_rect(&mut r);
        let mut low = LotDeveloperInterface::get_lowest_or_highest_area_altitude_by_int_rect(self, &r, true, true);
        let mut list: Vec<Rc<dyn LotInterface>> = Vec::new();
        self.lot_manager_rc().get_lots_surrounding_lot(Some(lot), &mut list, 15);
        for l in &list {
            if l.get_flags() & 3 != 0 {
                let a = l.get_altitude();
                low = if a < low { a } else { low };
            }
        }
        low
    }

    /// For a configuration compatible with water, takes the first cell of the rect (x outer, z inner) that has water: its centre's water level + 0.5.
    /// Otherwise, with a = corners[facing] and b = corners[(facing + 1) % 4], the result is |a - b| * 0.5 + min(a, b). The two floats are not used.
    pub fn pick_lot_foundation_altitude(
        &self,
        lot: &dyn LotInterface,
        _bottom: f32,
        _highest: f32,
        corners: &[f32; 4],
    ) -> f32 {
        if let Some(cfg) = lot.get_lot_configuration()
            && cfg.is_compatible_with_water()
        {
            let terrain = ctx().terrain();
            let mut r = empty_rect();
            lot.get_bounding_rect(&mut r);
            let mut x = r.x1;
            while x <= r.x2 {
                let mut z = r.y1;
                while z <= r.y2 {
                    if terrain.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) {
                        let (mut fx, mut fz) = (0.0f32, 0.0f32);
                        self.city_rc().cell_center_to_position(x, z, &mut fx, &mut fz);
                        return terrain.get_water_level_xz(fx, fz) + 0.5;
                    }
                    z += 1;
                }
                x += 1;
            }
        }
        corner_pick_altitude(lot.get_facing(), corners)
    }

    /// Terrain altitude by vertex at (x1, z1), (x2 + 1, z1), (x2 + 1, z2 + 1) and (x1, z2 + 1).
    pub fn get_corner_altitudes(&self, r: &GridRect<i32>, out: &mut [f32; 4], b: bool) {
        out[0] = LotDeveloperInterface::get_terrain_altitude_by_vertex(self, r.x1, r.y1, b);
        out[1] = LotDeveloperInterface::get_terrain_altitude_by_vertex(self, r.x2.wrapping_add(1), r.y1, b);
        out[2] =
            LotDeveloperInterface::get_terrain_altitude_by_vertex(self, r.x2.wrapping_add(1), r.y2.wrapping_add(1), b);
        out[3] = LotDeveloperInterface::get_terrain_altitude_by_vertex(self, r.x1, r.y2.wrapping_add(1), b);
    }

    /// Removes the foundation at the lot's location and clears the lot's flag bits 0 and 1.
    pub fn remove_lot_foundation_of_lot(&self, lot: &dyn LotInterface) -> bool {
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        let r = LotDeveloperInterface::remove_lot_foundation(self, x, z);
        lot.set_flags(lot.get_flags() & !3);
        r
    }
}

impl Object for LotDeveloper {
    // Interface query: the three known IDs return the matching interface (0xe4fda3d4, 0x452294aa, and 0x4818e5d2 for this object). A match adds a reference and returns true; otherwise false.
    // AddRef increments the count. Release returns the new count while it is at least 2. Otherwise it shuts down and lets the owning Rc drop the object, returning 0.
    framework::interfaces! { LotDeveloper [ref_count => LotDeveloperInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn LotDeveloperInterface,
    } }
}

impl MessageTarget2Interface for LotDeveloper {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Handled by [`LotDeveloper::do_message_impl`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl LotDeveloper {
    /// The typed form of `read`: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, istream: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !istream.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(version) });
        }
        self.set_terrain_vertices_x(read_i32_checked(istream)?);
        let mut f = 0f32;
        if !istream.get_float32(&mut f) {
            return Err(LoadError::StreamError);
        }
        self.set_terrain_size_x(f);
        let mut f = 0f32;
        if !istream.get_float32(&mut f) {
            return Err(LoadError::StreamError);
        }
        self.set_terrain_size_z(f);
        // A building count beyond any real city is a corrupt save: stop before allocating it.
        let n = read_bounded_count(istream, MAX_SAVED_BUILDINGS)?;
        if istream.get_error() {
            return Err(LoadError::StreamError);
        }
        let s = istream;
        {
            let mut buildings = self.buildings.borrow_mut();
            buildings.resize(n as usize, None);
            for slot in buildings.iter_mut() {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let out: Option<Rc<dyn BuildingOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                *slot = out;
            }
        }
        let index = read_u32_checked(istream)?;
        if !self.buildings.borrow().is_empty() {
            // The saved animation cursor never points past the end of the list.
            let end = self.buildings.borrow().len();
            self.set_buildings_cursor(Some((index as usize).min(end)));
        }
        let mut b = 0u8;
        if !istream.get_uint8(&mut b) {
            return Err(LoadError::StreamError);
        }
        self.set_night_change_mode(b);
        let mut b = 0u8;
        if !istream.get_uint8(&mut b) {
            return Err(LoadError::StreamError);
        }
        self.set_buildings_lit(b != 0);
        self.set_animation_tick_ms(0);
        if istream.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for LotDeveloper {
    /// Writes version 1 (u16), the s32 and f32 fields, the deque size (u32) and each entry via the serializable writer, the iterator's distance from begin (u32), a u8, and a bool written as u8. Returns true when the stream has no error.
    /// A null iterator in a non-empty deque is written as distance 0.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        ostream.set_sint32(self.terrain_vertices_x());
        ostream.set_float32(self.terrain_size_x());
        ostream.set_float32(self.terrain_size_z());
        let buildings = self.buildings.borrow();
        ostream.set_uint32(buildings.len().trunc::<u32>());
        let s = ostream;
        for b in buildings.iter() {
            ::av_lib::load_save::write_serializable_rc(s, b.as_ref());
        }
        ostream.set_uint32(self.buildings_cursor().unwrap_or(0).trunc::<u32>());
        ostream.set_uint8(self.night_change_mode());
        ostream.set_uint8(u8::from(self.buildings_lit()));
        !ostream.get_error()
    }

    /// Reads the version, which must be 1, then the s32 and f32 fields and the count. The deque is resized to the count and each entry is read as a building occupant without adding a reference.
    /// The iterator index is applied only to a non-empty deque. Then a u8 and a bool (nonzero = true) are read, a field is set to 0, and it returns true when there is no stream error.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }

    framework::gzclsid! {
        return 0xa990_bfe0
    }
}

impl LotDeveloperInterface for LotDeveloper {
    /// Runs once: sets the static-initialized flag and reads the simulator tunables, then fills in each service that is still null from its SL global. Init fails if any of spCity, spLotManager, spOccupantManager, spPropManager, spBuildingDevelopmentSim, spPowerSim, spPlumbingSim, spFloraSim, spTerrain or spTrafficSim is still null; spDemolition is not checked.
    /// Copies the city's cell counts into the developer. For a new terrain it derives the x extent as `CellCountX` + 1, and the x and z spans as `CellWidth` * `CellCountX` and `CellWidth` * `CellCountZ`.
    /// Creates the blocking-lot filter (`AddRef`), zeroes a related field, and sets up the lot record covering the city's 4x4 blocks: (0, 0, CellCountX/4 - 1, CellCountZ/4 - 1), or 0 when there are fewer than 4 cells.
    /// Without `SL::spSimulator` it returns false. Otherwise it adds the developer as an agent (name `LotDeveloper`, kind 2) for phases 0, 4 and 6. spMS2 is required (null fails) and receives the nine [`INIT_NOTIFICATIONS`]. The ATM gets AddTickableObject(192), and is skipped if null. Then `InitBoundaryRules` runs.
    /// Finally the force-empty-lot flag is flipped and `SetForceEmptyLotBaseTextures` is called with the old value. Two state bytes are cleared, the developer is marked initialized, and it returns true. A null spDemolition panics; a null ATM is skipped.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        STATIC_INITIALIZED.store(true, Ordering::Relaxed);
        self.read_simulator_tunable_values();
        macro_rules! service {
            ($field:ident, $get:expr) => {
                if self.$field.borrow().is_none() {
                    let s = $get;
                    let missing = s.is_none();
                    *self.$field.borrow_mut() = s;
                    if missing {
                        return false;
                    }
                }
            };
        }
        service!(city, ctx().try_city());
        let city = self.city_rc();
        self.set_city_cells_x(city.cell_count_x());
        self.set_city_cells_z(city.cell_count_z());
        service!(lot_manager, ctx().try_lot_manager());
        service!(occupant_manager, ctx().try_occupant_manager());
        service!(prop_manager, ctx().try_prop_manager());
        service!(building_development_sim, ctx().try_building_development_sim());
        service!(power_sim, ctx().try_power_sim());
        service!(plumbing_sim, ctx().try_plumbing_sim());
        service!(flora_sim, ctx().try_flora_sim());
        if self.terrain.borrow().is_none() {
            let Some(t) = ctx().try_terrain() else { return false };
            *self.terrain.borrow_mut() = Some(t.clone());
            self.set_terrain_vertices_x(t.cell_count_x() + 1);
            let nx = t.cell_count_x().to_f32_lossy();
            let w = t.cell_width();
            self.set_terrain_size_x(w * nx);
            let nz = t.cell_count_z().to_f32_lossy();
            let w = t.cell_width();
            self.set_terrain_size_z(w * nz);
        }
        service!(traffic_sim, ctx().try_traffic_sim());
        if self.demolition.borrow().is_none() {
            let d = ctx().demolition();
            *self.demolition.borrow_mut() = Some(d);
        }
        if self.blocking_lot_filter.borrow().is_none() {
            let f = BlockingLotOccupantFilter::new();
            *self.blocking_lot_filter.borrow_mut() = Some(f);
        }
        self.set_daily_state(0);
        {
            let mut scan = self.daily_scan_mut();
            let st = scan.get_or_insert_with(|| {
                Box::new(DailyScanState {
                    word_0: 0,
                    word_4: 0,
                    word_8: 0,
                    word_c: 1,
                    rect: GridRect { x1: i32::MIN, y1: i32::MIN, x2: i32::MAX, y2: i32::MAX },
                })
            });
            let cx = city.cell_count_x();
            let x2 = cx / 4 - 1;
            let cz = city.cell_count_z();
            let z2 = cz / 4 - 1;
            st.rect.x1 = 0;
            st.rect.y1 = 0;
            st.rect.x2 = x2;
            st.rect.y2 = z2;
            if cx <= 3 {
                st.rect.x2 = 0;
            }
            if cz <= 3 {
                st.rect.y2 = 0;
            }
        }
        let Some(sim) = ctx().try_simulator() else { return false };
        let t = self.as_target();
        let name = EngineString::from_str("cSC4LotDeveloper");
        sim.add_agent(t.as_ref(), 0, &name, 2);
        sim.add_agent(t.as_ref(), 4, &name, 2);
        sim.add_agent(t.as_ref(), 6, &name, 2);
        if self.ms2.borrow().is_none() {
            let Some(ms2) = sl_ms2() else { return false };
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = &t {
                INIT_NOTIFICATIONS.add(&*ms2, t);
            }
        }
        if let Some(atm) = sl_atm() {
            atm.add_tickable_object(t.as_ref(), ANIMATION_TICK_PRIORITY);
        }
        self.init_boundary_rules();
        let old = self.force_empty_lot_base_textures();
        self.set_force_empty_lot_base_textures(!old);
        self.set_force_empty_lot_base_textures(old);
        self.set_has_demand(0);
        self.set_sim_date_threshold(0);
        self.set_initialized(true);
        true
    }

    /// Only runs when initialized. Releases and clears the deque (its iterator is kept), removes the agent from the city's simulator, and removes tickable object 192 from the ATM. It then removes the nine [`SHUTDOWN_NOTIFICATIONS`] from spMS2, releases every service and the blocking-lot filter, empties the boundary map, frees the lot iterator and the lot record, and releases spBuildingDevelopmentSim. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        self.buildings.borrow_mut().clear();
        let t = self.as_target();
        if let Some(sim) = self.city_rc().get_simulator() {
            sim.remove_agent_by_target(t.as_ref());
        }
        if let Some(atm) = sl_atm() {
            atm.remove_tickable_object(t.as_ref(), ANIMATION_TICK_PRIORITY);
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let (Some(ms2), Some(t)) = (ms2, &t) {
            SHUTDOWN_NOTIFICATIONS.remove(&*ms2, t);
        }
        drop(self.city.borrow_mut().take());
        drop(self.lot_manager.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.prop_manager.borrow_mut().take());
        drop(self.power_sim.borrow_mut().take());
        drop(self.plumbing_sim.borrow_mut().take());
        drop(self.flora_sim.borrow_mut().take());
        drop(self.terrain.borrow_mut().take());
        drop(self.traffic_sim.borrow_mut().take());
        drop(self.demolition.borrow_mut().take());
        drop(self.blocking_lot_filter.borrow_mut().take());
        self.boundary_rules_mut().clear();
        drop(self.lot_iterator.borrow_mut().take());
        drop(self.daily_scan_mut().take());
        drop(self.building_development_sim.borrow_mut().take());
        true
    }
    /// Returns the simulator type ID `0x6818e5c9`.
    fn get_simulator_type(&self) -> i32 {
        LOT_DEVELOPER_SIMULATOR_TYPE
    }
    /// Gives the lot the configuration, the building type, state 2, condition 1, `PickUnitToJoin`, flags with the low three bits cleared, and locked vertices, and removes the lot's zot prop of kind 6. Type 0 returns true.
    /// Otherwise, a water configuration whose `GetMaximumSlopeBeforeFoundation` is 0 tries `AddLotFoundation` (false, true, true). If that fails, or in any other case, the lot half is set up (`level_or_found_lot`, with the purpose taken from the profile's first field).
    /// Then `ClearLotBlockingObjects`, `GetPositionForBuilding` and `AddNewBuildingOccupant` run; any false result fails.
    /// Without a lot foundation the building half is set up (`level_or_found_building`). With `crane`, a construction occupant on the lot is inserted with `InsertOccupant`(.., 0). Without `crane`, the state becomes 3. Lot reference counting is handled by the Rc.
    fn start_construction(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        building_type: u32,
        with_crane: bool,
    ) -> bool {
        let lot = a0.expect("StartConstruction: lot null (the original crashes)");
        lot.set_lot_configuration(lot_configuration);
        lot.set_building_type(building_type);
        lot.set_state(Lot_HabitationState(2), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        lot.set_condition(Lot_BuildingCondition(1));
        self.pick_unit_to_join(lot);
        lot.set_flags(lot.get_flags() & !7);
        lot.set_vertices_are_locked(true);
        self.remove_building_zot_prop_kind(lot, 6);
        let mut ok = true;
        let mut built = None;
        if building_type != 0 {
            let cfg = lot_configuration.expect("StartConstruction: configuration null (the original crashes)");
            let purpose = self.bds().get_building_profile(building_type).purpose;
            let water = cfg.is_compatible_with_water();
            let mut foundation = false;
            let mut lot_half = true;
            if water
                && cfg.get_maximum_slope_before_foundation() == 0.0
                && LotDeveloperInterface::add_lot_foundation_by_configuration(
                    self,
                    Some(lot),
                    Some(cfg),
                    false,
                    true,
                    true,
                )
            {
                foundation = true;
                lot_half = false;
            }
            if lot_half {
                foundation = self.level_or_found_lot(lot, cfg, purpose, water);
            }
            self.clear_lot_blocking_objects(&**lot, Some(cfg), 0, foundation);
            let mut pos = [0.0f32; 3];
            let mut facing = 0i32;
            LotDeveloperInterface::get_position_for_building(self, Some(lot), &mut pos, &mut facing);
            match self.bds().add_new_building_occupant_at(building_type, &mut pos, facing) {
                None => ok = false,
                Some(b) => {
                    if !foundation {
                        self.level_or_found_building(lot, &b, Some(cfg), water);
                    }
                    ok = true;
                    if with_crane {
                        let crane = create_construction_occupant();
                        crane.set_lot(Some(lot));
                        self.occupant_manager_rc().insert_occupant(crane.as_occupant().as_ref(), 0);
                    }
                    built = Some(b);
                }
            }
        }
        if !with_crane {
            lot.set_state(Lot_HabitationState(3), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        }
        // This exists only in Avenue: the object mods learn of the lot and the building now standing on it.
        if let Some(b) = &built {
            report_construction(lot, b);
        }
        ok
    }
    /// With a configuration, type 0 and a primary building object that has IDs, it collects into a set each ID that `IsBuildingTypeValid` accepts. For the other IDs it uses the types from `GetBuildingTypesByFamily(set, ID)`. The type is the set's first element, or 0 if the set is empty; the set's iteration order decides which element is first.
    /// `StartConstruction` is then called in every case.
    fn construct_default_lot(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        building_type: u32,
        crane: bool,
    ) -> bool {
        let Some(cfg) = lot_configuration.filter(|_| building_type == 0) else {
            return LotDeveloperInterface::start_construction(self, lot, lot_configuration, building_type, crane);
        };
        let Some(obj) = cfg.get_primary_building_configuration_object() else {
            return LotDeveloperInterface::start_construction(self, lot, lot_configuration, building_type, crane);
        };
        let ids = lot_object(&obj).ids.clone();
        if ids.is_empty() {
            return LotDeveloperInterface::start_construction(self, lot, lot_configuration, building_type, crane);
        }
        let mut set: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
        let bds = self.bds();
        for &id in &ids {
            if bds.is_building_type_valid(id) {
                set.insert(id);
            } else {
                bds.get_building_types_by_family(&mut set, id);
            }
        }
        let t = set.iter().next().copied().unwrap_or(0);
        LotDeveloperInterface::start_construction(self, lot, lot_configuration, t, crane)
    }
    /// Sets the state to 4 with the given vacate reason.
    fn abandon_building(&self, a0: Option<&Rc<dyn LotInterface>>, vacate_reason: Lot_VacateReason) {
        let lot = a0.expect("AbandonBuilding: lot null (the original crashes)");
        lot.set_state(Lot_HabitationState(4), BuildingOccupant_WealthType(0), vacate_reason);
        // This exists only in Avenue: the object mods learn that the lot changed.
        report_object(avenue_mod_api::ChangeKind::Updated, &**lot, None);
    }
    /// Let d be the building profile's wealth minus `GetWealth(type)`. The condition is 2 when d is 1, 3 when d is 2, and otherwise whether the lot's [`PROP_NO_POWER_DAYS`] is nonzero (0 if absent).
    /// Sets state 3 with the wealth, applies the condition, and calls SetPopulation(type, GetAvailableCapacity(type, false)), returning its result.
    fn reoccupy_building(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
    ) -> i32 {
        let lot = a0.expect("ReoccupyBuilding: lot null (the original crashes)");
        let bt = lot.get_building_type(false);
        let bds = self.bds();
        let profile = bds.get_building_profile(bt.cast_unsigned());
        let wealth = bds.get_wealth(developer_type);
        let d = (profile.wealth.cast_signed()).wrapping_sub(wealth.0.cast_signed());
        let holder = lot_holder(&**lot);
        let mut cond: u32 = match holder.get_property(PROP_NO_POWER_DAYS) {
            None => 0,
            Some(p) => u32::from(variant_u32(&*p.get_property_value()) != 0),
        };
        if d == 1 {
            cond = 2;
        } else if d == 2 {
            cond = 3;
        }
        lot.set_state(Lot_HabitationState(3), wealth, Lot_VacateReason(0));
        lot.set_condition(Lot_BuildingCondition(cond));
        let cap = lot.get_available_capacity(developer_type, false).trunc::<u16>();
        i32::from(lot.set_population(developer_type, cap))
    }
    /// Does nothing without a configuration. Otherwise it clears the lot's buildings (ClearLotBuildings(lot, 1, true, 0)), gets the position via `GetPositionForBuilding`, and adds the new building occupant.
    /// A new building on a lot without flag bits 0 or 1 goes through the building half (`level_or_found_building`). Then sets state 3 with 0, 0.
    fn change_building(&self, a0: Option<&Rc<dyn LotInterface>>, building_type: u32) {
        let lot = a0.expect("ChangeBuilding: lot null (the original crashes)");
        let Some(cfg) = lot.get_lot_configuration() else { return };
        // This exists only in Avenue: the object mods learn that the old building went and the new one came.
        report_building_removed(&**lot);
        self.clear_lot_buildings(lot, Lot_HabitationState(1), true, 0);
        let mut pos = [0.0f32; 3];
        let mut facing = 0i32;
        LotDeveloperInterface::get_position_for_building(self, Some(lot), &mut pos, &mut facing);
        if let Some(b) = self.bds().add_new_building_occupant_at(building_type, &mut pos, facing) {
            let flags = lot.get_flags();
            let water = cfg.is_compatible_with_water();
            if flags.trailing_zeros() >= 2 {
                self.level_or_found_building(lot, &b, Some(&cfg), water);
            }
            report_object(avenue_mod_api::ChangeKind::Created, &**lot, Some(&b));
        }
        lot.set_state(Lot_HabitationState(3), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
    }
    /// Removes the lot's building zot prop by delegating with a 0 argument.
    fn remove_building_zot_prop(&self, lot: Option<&Rc<dyn LotInterface>>) {
        self.remove_building_zot_prop_kind(lot.expect("cISC4Lot null (the original crashes)"), 0);
    }
    /// For a lot with flag bit 0, demolishes the flora on its cells (DemolishFloraInCellArea(rect, 0)). Then removes the lot props and network connection nodes, and clears the lot's buildings with (lot, 5, true, 0).
    fn start_demolish_lot(&self, a0: Option<&Rc<dyn LotInterface>>) {
        let lot = a0.expect("StartDemolishLot(null) (the original crashes)");
        if lot.get_flags() & 1 != 0 {
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            self.flora_sim_rc().demolish_flora_in_cell_area(&r, 0);
        }
        self.remove_lot_props(lot);
        self.remove_network_connection_nodes(&**lot);
        // This exists only in Avenue: the object mods learn that the building is going.
        report_building_removed(&**lot);
        self.clear_lot_buildings(lot, Lot_HabitationState(5), true, 0);
    }
    /// An initialized lot moves to state 6 and is cleared with `ClearLot`. Zone types in [`END_DEMOLISH_DELETE_ZONES`] (unsigned values up to 15) are deleted through spLotManager.
    fn end_demolish_lot(&self, a0: Option<&Rc<dyn LotInterface>>) {
        let lot = a0.expect("EndDemolishLot: lot null (the original crashes)");
        if !lot.is_initialized() {
            return;
        }
        lot.set_state(Lot_HabitationState(6), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        self.clear_lot(lot);
        let zone = lot.get_zone_type().cast_unsigned();
        if zone <= 15 && (END_DEMOLISH_DELETE_ZONES >> zone) & 1 != 0 {
            self.lot_manager_rc().delete_lot(Some(lot));
        }
    }
    /// States 5 and 6 are returned unchanged. A first building supplies its position, bounding box and a burnt-building prop; the size is 2 * max(dz, dx). Clears the lot's buildings (lot, 6, false, 4), then removes the lot props and network connection nodes.
    /// With a building: adds a terrain decal ([`EXPLODE_DECAL_TYPE`]..) through spPropManager's `AddLotProp`, adds rubble props over the box with `AddLotRubbleProps`, then adds the burnt building's prop with `AddLotProp`. Burnt: SetCondition(6). Building type 0; returns 0.
    fn explode_lot(&self, a0: Option<&Rc<dyn LotInterface>>, burnt_decal: bool) -> i32 {
        let lot = a0.expect("ExplodeLot: lot null (the original crashes)");
        let st = lot.get_state().0.cast_signed();
        if st == 5 {
            return st;
        }
        let st = lot.get_state().0.cast_signed();
        if st == 6 {
            return st;
        }
        let mut pos = [0.0f32; 3];
        let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
        let mut size = 0.0f32;
        let burnt_building = match LotDeveloperInterface::get_first_building(self, Some(lot)) {
            None => None,
            Some(b) => {
                b.as_occupant().get_position(&mut pos);
                b.as_occupant().get_bounding_box(&mut lo, &mut hi);
                let dx = hi[0] - lo[0];
                let dz = hi[2] - lo[2];
                let m = if dz > dx { dz } else { dx };
                size = m + m;
                Some(new_burnt_building_prop(&b.as_occupant()))
            }
        };
        self.clear_lot_buildings(lot, Lot_HabitationState(6), false, 4);
        self.remove_lot_props(lot);
        self.remove_network_connection_nodes(&**lot);
        if burnt_building.is_some() {
            let instance = if burnt_decal { EXPLODE_DECAL_INSTANCE_BURNT } else { EXPLODE_DECAL_INSTANCE };
            let decal = new_terrain_decal_prop(EXPLODE_DECAL_TYPE, EXPLODE_DECAL_GROUP, instance, size, &pos);
            ctx().prop_manager().add_lot_prop_occupant(Some(lot), Some(&decal));
            self.add_lot_rubble_props(lot, &lo, &hi, burnt_decal);
        }
        if let Some(bb) = burnt_building {
            ctx().prop_manager().add_lot_prop_occupant(Some(lot), Some(&bb));
        }
        if burnt_decal {
            lot.set_condition(Lot_BuildingCondition(6));
        }
        lot.set_building_type(0);
        0
    }
    /// Returns the vertex altitude, or the water level above it when asked.
    fn get_terrain_altitude_by_vertex(&self, x: i32, z: i32, include_water: bool) -> f32 {
        let t = self.terrain_rc();
        let i = x.wrapping_add(z.wrapping_mul(self.terrain_vertices_x()));
        let alt = t.get_altitude_by_index(i);
        if include_water {
            let w = t.get_water_level_by_index(i);
            if w > alt {
                return w;
            }
        }
        alt
    }
    /// Returns the lowest (true) or highest (false) vertex altitude over the area (see [`area_vertices`]). The search starts from `FLT_MAX` for lowest and -`FLT_MAX` for highest.
    fn get_lowest_or_highest_area_altitude_by_int_rect(
        &self,
        rect: &GridRect<i32>,
        find_lowest: bool,
        include_water: bool,
    ) -> f32 {
        let mut best = if find_lowest { f32::MAX } else { -f32::MAX };
        area_vertices(rect, |x, z| {
            let v = self.get_terrain_altitude_by_vertex(x, z, include_water);
            if find_lowest {
                if best > v {
                    best = v;
                }
            } else if v > best {
                best = v;
            }
            true
        });
        best
    }
    /// Returns the lowest (true) or highest (false) altitude over a float rect. The rect is clamped to the city: the low corner by max(0, v), so -0.0 is kept, and the far corner to the city size minus 0.1 unless it is already below that; a NaN is kept.
    /// The search starts from `FLT_MAX` for lowest and -`FLT_MAX` for highest. It first scans the vertices inside: x runs from (int)((x1 + 16) * 0.0625) to (int)(x2 * 0.0625) (x outer, z inner), each through `GetTerrainAltitudeByVertex`.
    /// It then walks the four edges through the terrain's GetAltitude(x, z) and, when a2 is set, its GetWaterLevel(x, z) if that is higher. Steps are 4 m and end exactly on the far end: along z = z1, then along x = x2, along z = z2, then along x = x1.
    fn get_lowest_or_highest_area_altitude_by_float_rect(
        &self,
        rect: &GridRect<f32>,
        find_lowest: bool,
        include_water: bool,
    ) -> f32 {
        let x1 = if 0.0f32 > rect.x1 { 0.0f32 } else { rect.x1 };
        let z1 = if 0.0f32 > rect.y1 { 0.0f32 } else { rect.y1 };
        let size_x = self.terrain_size_x();
        let size_z = self.terrain_size_z();
        let x2 = if size_x <= rect.x2 { size_x + -0.1f32 } else { rect.x2 };
        let z2 = if size_z <= rect.y2 { -0.1f32 + size_z } else { rect.y2 };
        let mut best = if find_lowest { f32::MAX } else { -f32::MAX };
        // Both branches compare with ucomiss and keep the old value on equality or NaN.
        let take = |best: &mut f32, h: f32| {
            if find_lowest {
                if *best > h {
                    *best = h;
                }
            } else if h > *best {
                *best = h;
            }
        };
        let ix0 = cvttss2si((x1 + 16.0f32) * 0.0625f32);
        let ix1 = cvttss2si((x2 + 0.0f32) * 0.0625f32);
        if ix1 >= ix0 {
            let iz0 = cvttss2si((16.0f32 + z1) * 0.0625f32);
            let iz1 = cvttss2si((0.0f32 + z2) * 0.0625f32);
            if iz1 >= iz0 {
                let mut x = ix0;
                loop {
                    let mut z = iz0;
                    loop {
                        take(&mut best, self.get_terrain_altitude_by_vertex(x, z, include_water));
                        let more = z < iz1;
                        z = z.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                    let more = x < ix1;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
        }
        // `terrain` is read again before each call (a null terrain only crashes when sampled).
        let sample = |x: f32, z: f32| -> f32 {
            let t = self.terrain_rc();
            let alt = t.get_altitude(x, z);
            if include_water {
                let w = t.get_water_level_xz(x, z);
                if w > alt {
                    return w;
                }
            }
            alt
        };
        // One edge: from `from` while below `to`, +4 each step, the last step clamped to `to`.
        let edge = |best: &mut f32, from: f32, to: f32, at: &dyn Fn(f32) -> (f32, f32)| {
            if !(to > from) {
                return;
            }
            let mut p = from;
            loop {
                let (x, z) = at(p);
                take(best, sample(x, z));
                let next = p + 4.0f32;
                if to > p && next >= to {
                    p = to;
                } else if to > next {
                    p = next;
                } else {
                    break;
                }
            }
        };
        edge(&mut best, x1, x2, &|x| (x, z1));
        edge(&mut best, z1, z2, &|z| (x2, z));
        edge(&mut best, x1, x2, &|x| (x, z2));
        edge(&mut best, z1, z2, &|z| (x1, z));
        best
    }
    /// Returns the average altitude over the int rect: the sum in vertex order divided by the int count. An empty area gives NaN (0/0).
    fn get_average_area_altitude(&self, rect: &GridRect<i32>, include_water: bool) -> f32 {
        let mut sum = 0.0f32;
        let mut n = 0i32;
        area_vertices(rect, |x, z| {
            sum += self.get_terrain_altitude_by_vertex(x, z, include_water);
            n = n.wrapping_add(1);
            true
        });
        sum / n.to_f32_lossy()
    }
    /// A negative altitude means use the area's average (including water). The inner vertices (x1+1..=x2, y1+1..=y2) that are not under water (when a2 is set), and, unless a3 is set, are not higher than the altitude by more than a fixed threshold, go to `ModifyTerrainHeight`. Returns how many.
    fn level_area_internal_vertices(
        &self,
        rect: &GridRect<i32>,
        target_altitude: f32,
        skip_water: bool,
        ignore_tolerance: bool,
        lot: Option<&Rc<dyn LotInterface>>,
    ) -> i32 {
        let mut alt = target_altitude;
        if 0.0 > alt {
            alt = self.get_average_area_altitude(rect, true);
        }
        let mut count = 0i32;
        let mut x = rect.x1;
        if x >= rect.x2 {
            return 0;
        }
        loop {
            x = x.wrapping_add(1);
            let mut z = rect.y1;
            while z < rect.y2 {
                z = z.wrapping_add(1);
                if skip_water && self.terrain_rc().is_water_vertex(x.cast_unsigned(), z.cast_unsigned()) {
                    continue;
                }
                let v = self.get_terrain_altitude_by_vertex(x, z, true);
                if !ignore_tolerance && !(v - alt > self.level_height_tolerance()) {
                    continue;
                }
                self.demolition_rc().modify_terrain_height(true, true, x, z, x, z, alt, lot, 5, None);
                count = count.wrapping_add(1);
            }
            if x >= rect.x2 {
                break;
            }
        }
        count
    }
    /// The bool argument is not read.
    fn level_bordering_vertices(
        &self,
        rect: &GridRect<i32>,
        target_altitude: f32,
        _a2: bool,
        lot: Option<&Rc<dyn LotInterface>>,
    ) {
        self.demolition_rc().modify_terrain_height(
            true,
            true,
            rect.x1,
            rect.y1,
            rect.x2.wrapping_add(1),
            rect.y2.wrapping_add(1),
            target_altitude,
            lot,
            5,
            None,
        );
    }
    /// Levels the area to its average altitude. The float argument is not read, since the average call overwrites it. Levelling is skipped when the slope is above the limit; a limit of `FLT_MAX`, or 1000 or more, means no limit.
    /// Returns the result of `ModifyTerrainHeight`.
    fn attempt_area_levelling(
        &self,
        rect: &GridRect<i32>,
        _a1: f32,
        include_water: bool,
        allow_water: bool,
        max_slope: f32,
        lot: Option<&Rc<dyn LotInterface>>,
    ) -> bool {
        let avg = self.get_average_area_altitude(rect, include_water);
        let mut limit = max_slope;
        if limit == f32::MAX {
            limit = self.max_levelling_slope();
        }
        if 1000.0 > limit && self.get_area_slope(rect, include_water) > limit {
            return false;
        }
        let r = self.demolition_rc().modify_terrain_height(
            true,
            allow_water,
            rect.x1,
            rect.y1,
            rect.x2.wrapping_add(1),
            rect.y2.wrapping_add(1),
            avg,
            lot,
            5,
            None,
        );
        r.trunc::<u8>() != 0
    }
    /// Writes the cells of the occupant's bounding box shrunk by 0.05. The return value is the low byte left by the last position-to-cell lookup, which is the z cell that lookup stored, so that is what this returns.
    fn get_occupant_cell_coverage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_rect: &mut GridRect<i32>,
    ) -> bool {
        let occ = occupant.expect("cISC4Occupant null (the original crashes)");
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        occ.get_bounding_box(&mut lo, &mut hi);
        lo[0] += 0.05;
        lo[2] += 0.05;
        hi[0] += -0.05;
        hi[2] += -0.05;
        let city = self.city_rc();
        city.position_to_cell(lo[0], lo[2], &mut out_rect.x1, &mut out_rect.y1);
        city.position_to_cell(hi[0], hi[2], &mut out_rect.x2, &mut out_rect.y2);
        out_rect.y2.trunc::<u8>() != 0
    }
    /// Always returns false.
    fn is_area_developed(&self, _a0: &GridRect<i32>) -> bool {
        false
    }
    fn is_lot_developed(&self, lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let mut r = rect0();
        lot.expect("cISC4Lot null (the original crashes)").get_bounding_rect(&mut r);
        self.is_area_developed(&r)
    }
    /// Checks that every vertex lies within a fixed tolerance of the first vertex's altitude. The first vertex is always taken with water.
    fn is_area_flat(&self, rect: &GridRect<i32>, area_flat: bool) -> bool {
        let base = self.get_terrain_altitude_by_vertex(rect.x1, rect.y1, true);
        area_vertices(rect, |x, z| {
            !((self.get_terrain_altitude_by_vertex(x, z, area_flat) - base).abs() > self.flat_tolerance())
        })
    }
    fn is_lot_flat(&self, lot: Option<&Rc<dyn LotInterface>>, lot_flat: bool) -> bool {
        let mut r = rect0();
        lot.expect("cISC4Lot null (the original crashes)").get_bounding_rect(&mut r);
        self.is_area_flat(&r, lot_flat)
    }
    /// Returns the highest minus the lowest altitude over the area. Min/max semantics apply, so a NaN altitude leaves the running value unchanged.
    fn get_area_altitude_range(&self, rect_area: &GridRect<i32>, use_terrain_flag: bool) -> f32 {
        let mut hi = -f32::MAX;
        let mut lo = f32::MAX;
        area_vertices(rect_area, |x, z| {
            let v = self.get_terrain_altitude_by_vertex(x, z, use_terrain_flag);
            lo = if v < lo { v } else { lo };
            hi = if v > hi { v } else { hi };
            true
        });
        hi - lo
    }
    fn get_lot_altitude_range(&self, lot: Option<&Rc<dyn LotInterface>>, use_terrain_flag: bool) -> f32 {
        let mut r = rect0();
        lot.expect("cISC4Lot null (the original crashes)").get_bounding_rect(&mut r);
        self.get_area_altitude_range(&r, use_terrain_flag)
    }
    /// Returns (highest - lowest) divided by the distance between their vertices, scaled down past the thresholds 6, 5, 4 and 3. When no vertex sets a point (empty area or all NaN), both points default to (0, 0).
    fn get_area_slope(&self, rect: &GridRect<i32>, water: bool) -> f32 {
        let mut hi = -f32::MAX;
        let mut lo = f32::MAX;
        let mut lo_pt = [0f32; 2];
        let mut hi_pt = [0f32; 2];
        area_vertices(rect, |x, z| {
            let fx = x.to_f32_lossy();
            let v = self.get_terrain_altitude_by_vertex(x, z, water);
            if lo > v {
                lo_pt = [fx, z.to_f32_lossy()];
                lo = v;
            }
            if v > hi {
                hi_pt = [fx, z.to_f32_lossy()];
                hi = v;
            }
            true
        });
        let mut len = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_2d(&lo_pt, &hi_pt);
        if len == 0.0 {
            return 0.0;
        }
        len = if 6.0 < len { len * 0.25 } else { len };
        len = if 5.0 < len { len * 0.3 } else { len };
        if len > 4.0 {
            len *= 0.35;
        } else if len > 3.0 {
            len *= 0.4;
        }
        (hi - lo) / len
    }
    fn get_lot_slope(&self, lot: Option<&Rc<dyn LotInterface>>, water: bool) -> f32 {
        let mut r = rect0();
        lot.expect("cISC4Lot null (the original crashes)").get_bounding_rect(&mut r);
        self.get_area_slope(&r, water)
    }
    fn get_occupant_slope(&self, occupant: Option<&Rc<dyn OccupantInterface>>, water: bool) -> f32 {
        let mut r = rect0();
        self.get_occupant_cell_coverage(occupant, &mut r);
        self.get_area_slope(&r, water)
    }
    /// Returns the cell count times the cost curve evaluated at slope/16, truncated to a 64-bit integer.
    fn get_lot_development_cost(&self, rect: &GridRect<i32>) -> i64 {
        let w = rect.x2.wrapping_add(1).wrapping_sub(rect.x1);
        let h = rect.y2.wrapping_add(1).wrapping_sub(rect.y1);
        let slope = self.get_area_slope(rect, true);
        let v = lot_dev_curve_output(&self.response_curve_ref(), slope * 0.0625);
        cvtt64(h.to_f32_lossy() * (w.to_f32_lossy() * v))
    }
    /// Performs no null check on the unit, and sets a related field.
    fn remove_lot_from_its_business_unit(&self, a0: Option<&Rc<dyn LotInterface>>) {
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        lot.get_unit().expect("cISC4Lot::GetUnit null (the original crashes)").remove(Some(lot));
        self.set_unit_changed_flag(1);
    }
    /// The first member with road access and a building becomes every member's travel designate. A designate that left the unit or lost road access is reset.
    /// With none, each member leaves the unit and `PickUnitToJoin` is tried. The first that joins a unit takes all the members there, and that unit replaces the argument (if none joins, it is null).
    fn update_travel_designates(&self, out_business_unit: &mut Option<Rc<dyn BusinessUnitInterface>>) {
        let unit = out_business_unit.clone().expect("cISC4BusinessUnit null (the original crashes)");
        let members = unit.get_members();
        let first = members.iter().find(|l| l.has_road_access() && l.get_building().is_some()).cloned();
        if let Some(first) = first {
            for lot in &members {
                if let Some(d) = lot.get_travel_designate() {
                    let member = members.iter().any(|m| same_lot(m, &d));
                    if member && d.has_road_access() {
                        continue;
                    }
                    lot.set_travel_designate(None);
                }
                if !same_lot(&first, lot) {
                    lot.set_travel_designate(Some(&first));
                }
            }
            return;
        }
        let copy = unit.get_members();
        for lot in &copy {
            unit.remove(Some(lot));
            self.pick_unit_to_join(lot);
            if let Some(u) = lot.get_unit() {
                for l in &copy {
                    if let Some(lu) = l.get_unit() {
                        lu.remove(Some(l));
                    }
                    u.add(Some(l));
                }
                *out_business_unit = Some(u);
                return;
            }
        }
        *out_business_unit = None;
    }
    /// Resets all, then each member adds itself to its designate (or to itself).
    fn update_travel_populations(&self, business_unit: Option<&Rc<dyn BusinessUnitInterface>>) {
        let members = business_unit.expect("cISC4BusinessUnit null (the original crashes)").get_members();
        for l in &members {
            l.reset_travel_population();
        }
        for l in &members {
            match l.get_travel_designate() {
                Some(d) => d.add_travel_population(Some(l)),
                None => l.add_travel_population(Some(l)),
            }
        }
    }
    /// Only purposes 6 to 8 are considered. Returns true when a lot in the rect already has an anchor (occupant group 0x3000). Returns false when a surrounding lot (sides 1, 2, 4, 8) with a building, occupied or in a unit, has that purpose. Otherwise returns true.
    fn needs_anchor_building(&self, rect: &GridRect<i32>, purpose_type: BuildingOccupant_PurposeType) -> bool {
        let purpose = purpose_type.0;
        if purpose.wrapping_sub(6) > 2 {
            return false;
        }
        let lm = self.lot_manager_rc();
        let mut list = Vec::new();
        lm.get_lots_in_cell_rect(&mut list, rect.x1, rect.y1, rect.x2, rect.y2, false);
        for lot in &list {
            if let Some(b) = lot.get_building()
                && b.as_occupant().is_occupant_group(OCCUPANT_GROUP_ANCHOR)
            {
                return true;
            }
        }
        list.clear();
        for side in [1, 2, 4, 8] {
            lm.get_lots_surrounding_rect(rect, &mut list, side);
        }
        for lot in &list {
            let bt = lot.get_building_type(true);
            if bt == 0 {
                continue;
            }
            if (lot.get_state().0.cast_signed()) <= 1 && lot.get_unit().is_none() {
                continue;
            }
            if self.bds().get_building_profile(bt.cast_unsigned()).purpose == purpose {
                return false;
            }
        }
        true
    }
    /// Only lots in state 2 or higher are handled. Flag bits 0 and 1 call `UpdateLotFoundation` and `UpdateLotRetainingWalls`.
    /// Otherwise, unless `reason` is 5: if a configuration's `GetLotSlope` is above `GetMaximumSlopeBeforeFoundation`, AddLotFoundation(lot, cfg, HasObjectsOfType(7), false, true) is added. A slope magnitude above 0.25 runs `UpdateLotObjectAltitudes`.
    /// Then UpdateLotBaseTextureOccupant(lot, foundation added) and `UpdateSlope` run. Always returns true.
    fn update_lot_elements(&self, a0: Option<&Rc<dyn LotInterface>>, reason: u32) -> bool {
        let lot = a0.expect("UpdateLotElements: lot null (the original crashes)");
        if (lot.get_state().0.cast_signed()) < 2 {
            return true;
        }
        let mut added = false;
        if lot.get_flags() & 3 != 0 {
            LotDeveloperInterface::update_lot_foundation(self, Some(lot));
            LotDeveloperInterface::update_lot_retaining_walls(self, Some(lot));
        } else if reason != 5
            && let Some(cfg) = lot.get_lot_configuration()
        {
            let water = cfg.is_compatible_with_water();
            let slope = LotDeveloperInterface::get_lot_slope(self, Some(lot), water);
            let max_slope = cfg.get_maximum_slope_before_foundation();
            if slope > max_slope {
                let walls = cfg.has_objects_of_type(7);
                LotDeveloperInterface::add_lot_foundation_by_configuration(
                    self,
                    Some(lot),
                    Some(&cfg),
                    walls,
                    false,
                    true,
                );
                added = true;
            }
            if slope.abs() > 0.25 {
                self.update_lot_object_altitudes(lot);
            }
        }
        LotDeveloperInterface::update_lot_base_texture_occupant(self, Some(lot), added);
        lot.update_slope();
        true
    }
    /// Looks up the buildings (type 0x278128a0, at most 1) on the lot's cells. Takes the first one's building occupant interface (query 0x87dda3a9), releases it immediately, so the result is borrowed, then releases the occupant list. Returns none if the call fails or finds no building.
    fn get_first_building(&self, a0: Option<&Rc<dyn LotInterface>>) -> Option<Rc<dyn BuildingOccupantInterface>> {
        let lot = a0.expect("GetFirstBuilding: lot null (the original crashes)");
        let mut r = empty_rect();
        lot.get_bounding_rect(&mut r);
        let om = self.occupant_manager_rc();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let ok = om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            OCCUPANT_TYPE_BUILDING,
            1,
        );
        if list.is_empty() || !ok {
            return None;
        }
        let b = list[0].as_building_occupant();
        om.release_occupant_list(&mut list);
        b
    }
    /// Works out the position for a configuration object on a lot. The lot's corners are `CellCornerToPosition` of (x1, z1) and (x2 + 1, z2 + 1). Type 2 snaps x and z to the cell centre: ((int)(v * 0.0625) + 0.5) * 16.
    /// Facings 0 to 3 turn the object's x/z and its rect into world coordinates. Any other facing gives position 0 and rect (0, 1, 0, 1).
    /// The y comes from `GetAltitude` of a lot with flag bit 0. Otherwise it is the lot foundation's y, or else the terrain's `GetAltitude` for types 1, 2 and 4, or the rect's lowest altitude (false, `IsCompatibleWithWater`). The object's y is added. Facing out = (facing + 2) % 4.
    fn get_position_for_lot_configuration_object(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        lot_configuration_object: &LotConfigObject,
        out_vector: &mut [f32; 3],
        out_position: &mut i32,
    ) {
        let lot = a0.expect("GetPositionForLotConfigurationObject: lot null (the original crashes)");
        let o = lot_configuration_object;
        let mut r = empty_rect();
        lot.get_bounding_rect(&mut r);
        let city = self.city_rc();
        let (mut min_x, mut min_z) = (0.0f32, 0.0f32);
        city.cell_corner_to_position(r.x1, r.y1, &mut min_x, &mut min_z);
        let (mut max_x, mut max_z) = (0.0f32, 0.0f32);
        city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut max_x, &mut max_z);
        let facing = lot.get_facing();
        let (mut x, y, mut z) = (o.x, o.y, o.z);
        if o.kind == 2 {
            let cx = cvttss2si(x * 0.0625);
            let cz = cvttss2si(z * 0.0625);
            x = (cx.to_f32_lossy() + 0.5) * 16.0;
            z = (cz.to_f32_lossy() + 0.5) * 16.0;
        }
        let area = match facing {
            0 => {
                out_vector[0] = max_x - x;
                out_vector[2] = max_z - z;
                GridRect { x1: max_x - o.rect_10, y1: max_z - o.rect_14, x2: max_x - o.rect_18, y2: max_z - o.rect_1c }
            }
            1 => {
                out_vector[0] = z + min_x;
                out_vector[2] = max_z - x;
                GridRect { x1: o.rect_1c + min_x, y1: max_z - o.rect_10, x2: min_x + o.rect_14, y2: max_z - o.rect_18 }
            }
            2 => {
                out_vector[0] = x + min_x;
                out_vector[2] = z + min_z;
                GridRect { x1: o.rect_18 + min_x, y1: o.rect_1c + min_z, x2: min_x + o.rect_10, y2: min_z + o.rect_14 }
            }
            3 => {
                out_vector[0] = max_x - z;
                out_vector[2] = x + min_z;
                GridRect { x1: max_x - o.rect_14, y1: o.rect_18 + min_z, x2: max_x - o.rect_1c, y2: min_z + o.rect_10 }
            }
            _ => {
                out_vector[0] = 0.0;
                out_vector[2] = 0.0;
                GridRect { x1: 0.0, y1: 1.0, x2: 0.0, y2: 1.0 }
            }
        };
        let alt = if lot.get_flags() & 1 == 0 {
            match LotDeveloperInterface::get_lot_foundation(self, Some(lot)) {
                None => {
                    let water = lot_configuration.is_some_and(|c| c.is_compatible_with_water());
                    if o.kind <= 4 && (22u32 >> o.kind) & 1 != 0 {
                        self.terrain_rc().get_altitude(out_vector[0], out_vector[2])
                    } else {
                        LotDeveloperInterface::get_lowest_or_highest_area_altitude_by_float_rect(
                            self, &area, false, water,
                        )
                    }
                }
                Some(f) => {
                    let mut p = [0.0f32; 3];
                    f.as_occupant()
                        .expect("cISC4FoundationOccupant::AsOccupant null (the original crashes)")
                        .get_position(&mut p);
                    p[1]
                }
            }
        } else {
            lot.get_altitude()
        };
        out_vector[1] = y + alt;
        *out_position = facing.wrapping_add(i32::from(o.byte_2)) % 4;
    }
    /// Calls `GetPositionForLotConfigurationObject` for the configuration's primary building object. Does nothing without either.
    fn get_position_for_building(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        out_vector: &mut [f32; 3],
        out_position_for_building: &mut i32,
    ) {
        let lot = a0.expect("GetPositionForBuilding: lot null (the original crashes)");
        let Some(cfg) = lot.get_lot_configuration() else { return };
        let Some(obj) = cfg.get_primary_building_configuration_object() else { return };
        LotDeveloperInterface::get_position_for_lot_configuration_object(
            self,
            Some(lot),
            Some(&cfg),
            &obj,
            out_vector,
            out_position_for_building,
        );
    }
    /// Returns the base texture occupant at the lot's location (usage 2). When the flag is set, creates a new one (Init, usage 2) instead.
    fn get_lot_base_texture_occupant(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        out_lot_base_texture_occupant: &mut Option<Rc<dyn LotBaseTextureOccupantInterface>>,
        create_if_missing: bool,
    ) -> bool {
        *out_lot_base_texture_occupant = None;
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        let mut occ = None;
        if self.occupant_manager_rc().get_first_occupant_by_standard_city_cell(
            &mut occ,
            x,
            z,
            OCCUPANT_TYPE_LOT_BASE_TEXTURE,
        ) {
            let occ = occ.expect("GetFirstOccupantByStandardCityCell true without the occupant");
            if let Some(t) = occ.as_lot_base_texture_occupant() {
                t.set_usage(2);
                *out_lot_base_texture_occupant = Some(t);
            }
            return out_lot_base_texture_occupant.is_some();
        }
        if !create_if_missing {
            return false;
        }
        let t = create_lot_base_texture_occupant();
        t.as_occupant().expect("cISC4LotBaseTextureOccupant::AsOccupant null (the original crashes)").init();
        t.set_usage(2);
        *out_lot_base_texture_occupant = Some(t);
        true
    }
    /// Returns the rule for the packed key, falling back to key 0.
    /// With neither key present, zeros are returned. This cannot happen after `InitBoundaryRules`, since key 0 is always inserted.
    fn get_boundary_lot_texture(
        &self,
        boundary_type: &LotDeveloper_BoundaryType,
        out_texture: &mut u32,
        out_rotation: &mut u8,
        out_flip: &mut bool,
    ) {
        let key = boundary_type
            .v0
            .wrapping_mul(16)
            .wrapping_add(boundary_type.v1)
            .wrapping_mul(16)
            .wrapping_add(boundary_type.v2)
            .wrapping_mul(16)
            .wrapping_add(boundary_type.v3);
        let rules = self.boundary_rules_ref();
        let rule = rules.get(&key).or_else(|| rules.get(&0)).copied().unwrap_or_default();
        *out_texture = rule.texture;
        *out_rotation = rule.rotation;
        *out_flip = rule.flip != 0;
    }
    /// Zones 0, 11, 12 and 15 lose the base texture. Otherwise each cell of the lot gets one boundary texture in the zone's drag color. Its `BoundaryType` marks with 2 the side the lot faces and with 0 the sides where the same lot continues. For 1x1 lots of zones 7 to 9, all sides are 0.
    fn set_empty_lot_base_texture(&self, a0: Option<&Rc<dyn LotInterface>>) {
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        if zone_has_no_base_texture(lot.get_zone_type()) {
            self.remove_lot_base_texture(a0);
            return;
        }
        let specs = self.empty_lot_base_texture_specs(lot);
        self.apply_lot_base_texture_specs(lot, &specs);
    }
    /// When the force-empty flag is set, lots of textured zones go to `set_empty_lot_base_texture`. Otherwise each base texture object (kind 2) of the configuration inside the city gets one texture. Id 0 stays 0, and other ids are picked via `pick_lot_base_texture_for_lot`. The bool argument is unused.
    fn set_normal_lot_base_texture(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: bool,
    ) {
        let (Some(lot), Some(cfg)) = (a0, lot_configuration) else { return };
        if self.force_empty_lot_base_textures() && !zone_has_no_base_texture(lot.get_zone_type()) {
            self.set_empty_lot_base_texture(a0);
            return;
        }
        let mut r = rect0();
        lot.get_bounding_rect(&mut r);
        let arr = cfg.get_lot_configuration_object_array();
        let mut specs = Vec::new();
        for o in arr.iter() {
            let obj = lot_object(o);
            if obj.kind != 2 {
                continue;
            }
            let mut pos = [0f32; 3];
            let mut rot = 0i32;
            self.get_position_for_lot_configuration_object(a0, lot_configuration, o, &mut pos, &mut rot);
            if obj.ids.is_empty() {
                continue;
            }
            let tex = if obj.ids[0] == 0 {
                0
            } else {
                match self.pick_lot_base_texture_for_lot(&**lot, &obj.ids) {
                    0 => continue,
                    t => t,
                }
            };
            let Some((cx, cz)) = lot_object_texture_cell(&pos, self.city_cells_x(), self.city_cells_z()) else {
                continue;
            };
            let spec = LotBaseTextureOccupant_LotBaseTextureSpecification {
                texture_id: tex.cast_signed(),
                rotation: rot.trunc::<i8>(),
                flip: obj.flags_3,
                field_48: [0xff; 4],
                field_4c: [0xff; 2],
                ..Default::default()
            };
            specs.push(spec.at_cell(cx, cz));
        }
        if !specs.is_empty() {
            self.apply_lot_base_texture_specs(lot, &specs);
        }
    }
    /// Returns true while the occupant manager still holds the occupant after the release, i.e. the release count is nonzero.
    fn update_lot_base_texture_occupant(&self, lot: Option<&Rc<dyn LotInterface>>, added: bool) -> bool {
        let mut t = None;
        if !self.get_lot_base_texture_occupant(lot, &mut t, false) {
            return false;
        }
        t.expect("GetLotBaseTextureOccupant true without the occupant").update_vertex_altitudes(true, added, None);
        true
    }
    /// Returns the force-empty flag.
    fn get_force_empty_lot_base_textures(&self) -> bool {
        self.force_empty_lot_base_textures()
    }
    /// When the value changes, every lot in the lot manager gets either the empty or the normal base texture.
    fn set_force_empty_lot_base_textures(&self, force_empty: bool) {
        if force_empty == self.force_empty_lot_base_textures() {
            return;
        }
        self.set_force_empty_lot_base_textures(force_empty);
        let it = ctx().lot_manager().get_safe_lot_iterator();
        while let Some(lot) = lot_iterator_next(&it) {
            if self.force_empty_lot_base_textures() {
                self.set_empty_lot_base_texture(Some(&lot));
            } else {
                let cfg = lot.get_lot_configuration();
                self.set_normal_lot_base_texture(Some(&lot), cfg.as_ref(), true);
            }
        }
        it.release();
    }
    /// Returns the foundation at the occupant's x and z from `get_foundation_by_position`. The usage is 1 for buildings, 3 for props, and 4 otherwise.
    fn get_foundation_by_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        let occ = occupant.expect("GetFoundationByOccupant: occupant null (the original crashes)");
        let mut p = [0.0f32; 3];
        occ.get_position(&mut p);
        let t = occ.get_type();
        let usage = if t == OCCUPANT_TYPE_BUILDING {
            1
        } else if t == OCCUPANT_TYPE_PROP {
            3
        } else {
            4
        };
        LotDeveloperInterface::get_foundation_by_position(self, usage, p[0], p[2])
    }
    /// Looks at the foundations ([`OCCUPANT_TYPE_FOUNDATION`]) on cell (x, z) and returns the first whose usage equals `usage`.
    fn get_foundation_by_standard_city_cell(
        &self,
        usage: i32,
        x: i32,
        z: i32,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        let cell = [x, z];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !self.occupant_manager_rc().get_occupants_by_standard_city_cells(
            &mut list,
            Some(&cell),
            Some(&cell),
            OCCUPANT_TYPE_FOUNDATION,
            u32::MAX,
        ) {
            return None;
        }
        Self::foundation_with_usage(&list, usage)
    }
    /// Searches the foundations in the box from (x - 0.05, -`f32::MAX`, z + 0.05) to (x - 0.05, `f32::MAX`, z + 0.05). Both corners use x - 0.05 and z + 0.05. Returns the first foundation whose usage equals `usage`. A missing occupant-manager field is taken from the global occupant manager.
    fn get_foundation_by_position(
        &self,
        usage: i32,
        x_pos: f32,
        z_pos: f32,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        let x = x_pos + -0.05f32;
        let z = z_pos + 0.05f32;
        let lo = [x, -f32::MAX, z];
        let hi = [x, f32::MAX, z];
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        }
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !self.occupant_manager_rc().get_occupants_by_b_box(
            &mut list,
            Some(&lo),
            Some(&hi),
            OCCUPANT_TYPE_FOUNDATION,
            u32::MAX,
        ) {
            return None;
        }
        Self::foundation_with_usage(&list, usage)
    }
    /// Returns the usage-2 foundation on the lot's location cell.
    fn get_lot_foundation(&self, a0: Option<&Rc<dyn LotInterface>>) -> Option<Rc<dyn FoundationOccupantInterface>> {
        let lot = a0.expect("GetLotFoundation: lot null (the original crashes)");
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        LotDeveloperInterface::get_foundation_by_standard_city_cell(self, 2, x, z)
    }
    /// Removes the foundation found by `get_foundation_by_position`, with the removal flag set. For usage 2, it also clears flag bits 0 and 1 of the lot at cell (x / 16, z / 16), truncated to integers, looked up without creating one.
    fn remove_foundation(&self, usage: i32, x: f32, z: f32) -> bool {
        let mut ok = false;
        if let Some(f) = LotDeveloperInterface::get_foundation_by_position(self, usage, x, z) {
            let occ = f.as_occupant();
            self.occupant_manager_rc().remove_occupant(occ.as_ref(), true, 0);
            ok = true;
        }
        if usage != 2 {
            return ok;
        }
        if let Some(lot) = self.lot_manager_rc().get_lot(cvttss2si(x * 0.0625), cvttss2si(z * 0.0625), false) {
            lot.set_flags(lot.get_flags() & !3);
        }
        ok
    }
    /// Removes the usage-2 foundation on the cell, with the removal flag set. Also clears flag bits 0 and 1 on the lot at that cell, looked up without creating one.
    fn remove_lot_foundation(&self, x: i32, z: i32) -> bool {
        let mut ok = false;
        if let Some(f) = LotDeveloperInterface::get_foundation_by_standard_city_cell(self, 2, x, z) {
            let occ = f.as_occupant();
            self.occupant_manager_rc().remove_occupant(occ.as_ref(), true, 0);
            ok = true;
        }
        if let Some(lot) = self.lot_manager_rc().get_lot(x, z, false) {
            lot.set_flags(lot.get_flags() & !3);
        }
        ok
    }
    /// The altitude is the lot's current altitude when `keep_altitude` is set. Otherwise it is a picked foundation altitude from the lot's corner altitudes.
    /// `level` levels the inner vertices (for rects of 2 by 2 or more, altitude - 0.5) and the border vertices.
    /// A new type-2 foundation occupant is created centred at that altitude, sized (x2 - x1) * 16 + 16 by (z2 - z1) * 16 + 16, with the given facing and the lot foundation's bottom altitude. Its altitude is set, and its flags become (flags & !7) + 3.
    /// With `walls` set and the rect's highest altitude above that altitude, retaining walls and surrounding foundations are added.
    fn add_lot_foundation(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        foundation_type: u32,
        keep_altitude: bool,
        walls: bool,
        surrounding: bool,
    ) -> bool {
        let lot = a0.expect("AddLotFoundation: lot null (the original crashes)");
        let mut center = [0.0f32; 3];
        lot.get_center(&mut center);
        let mut r = empty_rect();
        lot.get_bounding_rect(&mut r);
        let facing = lot.get_facing();
        let w = (r.x2.wrapping_sub(r.x1) << 4).wrapping_add(16);
        let h = (r.y2.wrapping_sub(r.y1) << 4).wrapping_add(16);
        let bottom = self.get_lot_foundation_bottom_altitude(lot);
        let highest = LotDeveloperInterface::get_lowest_or_highest_area_altitude_by_int_rect(self, &r, false, true);
        let mut alt = if keep_altitude {
            lot.get_altitude()
        } else {
            let mut corners = [0.0f32; 4];
            self.get_corner_altitudes(&r, &mut corners, true);
            self.pick_lot_foundation_altitude(&**lot, bottom, highest, &corners)
        };
        center[1] = alt;
        if walls {
            if r.x2.wrapping_sub(r.x1) >= 2 && r.y2.wrapping_sub(r.y1) >= 2 {
                LotDeveloperInterface::level_area_internal_vertices(self, &r, alt + -0.5, true, true, Some(lot));
                alt = center[1];
            }
            LotDeveloperInterface::level_bordering_vertices(self, &r, alt, true, Some(lot));
        }
        let ok = self.bds().add_new_foundation_occupant_at(
            foundation_type,
            2,
            &center,
            w.to_f32_lossy(),
            h.to_f32_lossy(),
            facing,
            bottom,
        );
        lot.set_altitude(center[1]);
        lot.set_flags((lot.get_flags() & !7).wrapping_add(3));
        if highest > center[1] && surrounding {
            add_retaining_wall_occupant(lot, true);
            self.update_surrounding_lot_foundations(lot);
            update_surrounding_retaining_walls(lot);
        }
        ok
    }
    /// Returns false without a lot or configuration. The type is the configuration's stored type, or a random entry of the primary foundation object's ids (its own id when it has no ids). A type of 0 returns false. Otherwise the lot foundation is added with that type.
    fn add_lot_foundation_by_configuration(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        keep_altitude: bool,
        walls: bool,
        surrounding: bool,
    ) -> bool {
        let (Some(lot), Some(cfg)) = (a0, lot_configuration) else { return false };
        let mut t = self.default_lot_foundation_type();
        if let Some(obj) = cfg.get_primary_foundation_configuration_object() {
            let o = lot_object(&obj);
            t = if o.ids.is_empty() { o.dword_20 } else { o.ids[s_random_u32(o.ids.len().trunc::<u32>()) as usize] };
        }
        if t == 0 {
            return false;
        }
        LotDeveloperInterface::add_lot_foundation(self, Some(lot), t, keep_altitude, walls, surrounding)
    }
    /// Returns true when the slope across the cells from a0 to a1 (inclusive, stepping by 1) exceeds the stored threshold.
    fn is_lot_object_foundation_required(&self, a0: &[f32; 3], to: &[f32; 3]) -> bool {
        let city = self.city_rc();
        let mut r = rect0();
        city.position_to_cell(a0[0], a0[2], &mut r.x1, &mut r.y1);
        city.position_to_cell(to[0], to[2], &mut r.x2, &mut r.y2);
        r.x2 = r.x2.wrapping_add(1);
        r.y2 = r.y2.wrapping_add(1);
        self.get_area_slope(&r, true) > self.foundation_slope_limit()
    }
    fn is_lot_object_foundation_required_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.get_occupant_slope(occupant, true) > self.foundation_slope_limit()
    }
    /// Type 0 uses the building's foundation type property (`0x88fc_d877`). Other types use the stored type field. The foundation is placed at the building's position with the building's footprint, i.e. max minus min of its box.
    fn add_building_foundation(
        &self,
        building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        foundation_type: u32,
    ) -> bool {
        let b = building_occupant.expect("cISC4BuildingOccupant null (the original crashes)");
        let mut id = foundation_type;
        let mut pos = [0f32; 3];
        b.as_occupant().get_position(&mut pos);
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        b.as_occupant().get_bounding_box(&mut lo, &mut hi);
        let orientation = b.get_orientation();
        if id == 0 {
            let holder = b
                .as_occupant()
                .as_property_holder()
                .expect("cISC4Occupant::AsPropertyHolder null (the original crashes)");
            id = get_property_u32(&*holder, PROP_FOUNDATION_TYPE, id);
            if id == 0 {
                id = self.default_building_foundation_type();
            }
        }
        self.bds().add_new_foundation_occupant_at(id, 1, &pos, hi[0] - lo[0], hi[2] - lo[2], orientation, -1.0)
    }
    /// Uses the primary building object's id. If there is none, uses the building's foundation type property, falling back to the stored type when the property is absent. A type of 0 adds no foundation.
    fn add_building_foundation_by_configuration(
        &self,
        building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        let cfg = lot_configuration.expect("cISC4LotConfiguration null (the original crashes)");
        if let Some(o) = cfg.get_primary_building_configuration_object() {
            let t = lot_object(&o).dword_20;
            if t != 0 {
                return self.add_building_foundation(building_occupant, t);
            }
        }
        let b = building_occupant.expect("cISC4BuildingOccupant null (the original crashes)");
        let holder =
            b.as_occupant().as_property_holder().expect("cISC4Occupant::AsPropertyHolder null (the original crashes)");
        let foundation = get_property_u32(&*holder, PROP_FOUNDATION_TYPE, self.default_building_foundation_type());
        if foundation == 0 {
            return false;
        }
        self.add_building_foundation(building_occupant, foundation)
    }
    fn remove_building_foundation(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let mut p = [0f32; 3];
        occupant.expect("cISC4Occupant null (the original crashes)").get_position(&mut p);
        self.remove_foundation(1, p[0], p[2])
    }
    /// Lots with flag 1 or 2 get their foundation again with the same type, or a new one from the configuration. Without those flags, returns the low byte of the flags.
    fn update_lot_foundation(&self, a0: Option<&Rc<dyn LotInterface>>) -> bool {
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        let flags = lot.get_flags();
        if flags.trailing_zeros() >= 2 {
            return flags.trunc::<u8>() != 0;
        }
        match self.get_lot_foundation(a0) {
            None => {
                let cfg = lot.get_lot_configuration();
                self.add_lot_foundation_by_configuration(a0, cfg.as_ref(), true, false, false)
            }
            Some(f) => {
                let t = f.get_foundation_type();
                self.remove_lot_foundation_of_lot(&**lot);
                self.add_lot_foundation(a0, t.cast_unsigned(), true, false, false)
            }
        }
    }
    fn update_lot_retaining_walls(&self, lot: Option<&Rc<dyn LotInterface>>) -> i32 {
        update_retaining_walls(lot)
    }
    /// Creates prop a2 at the position of configuration object a1, tagged with that object's stored tag.
    fn create_lot_prop(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        object_index: u32,
        prop_id: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let lot = a0?;
        let cfg = lot.get_lot_configuration()?;
        let arr = cfg.get_lot_configuration_object_array();
        let o = &arr[object_index as usize];
        let mut pos = [0f32; 3];
        let mut rot = 0i32;
        self.get_position_for_lot_configuration_object(a0, Some(&cfg), o, &mut pos, &mut rot);
        if prop_id == 0 {
            return None;
        }
        let occ = add_lot_prop_occupant(&*self.prop_manager_rc(), prop_id, &pos, rot)?;
        occ.set_lot_tag(lot_object(o).object_id);
        Some(occ)
    }
    /// Returns the last occupant among the lot's cells inside its corners whose lot tag equals object a1's tag.
    fn get_lot_configuration_object_occupant(
        &self,
        a0: Option<&Rc<dyn LotInterface>>,
        object_index: u32,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
    ) -> bool {
        *out_occupant = None;
        let Some(lot) = a0 else { return false };
        let mut r = rect0();
        lot.get_bounding_rect(&mut r);
        let city = self.city_rc();
        let (mut min_x, mut min_z, mut max_x, mut max_z) = (0f32, 0f32, 0f32, 0f32);
        city.cell_corner_to_position(r.x1, r.y1, &mut min_x, &mut min_z);
        city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut max_x, &mut max_z);
        let Some(cfg) = lot.get_lot_configuration() else { return false };
        let arr = cfg.get_lot_configuration_object_array();
        let tag = lot_object(&arr[object_index as usize]).object_id;
        let mut list = Vec::new();
        if !self.occupant_manager_rc().get_occupants_by_standard_city_cells_filter(
            &mut list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            None,
            0xffff_ffff,
        ) {
            return false;
        }
        for occ in &list {
            let mut p = [0f32; 3];
            occ.get_position(&mut p);
            if !(max_z >= p[2] && p[0] >= min_x && p[2] >= min_z && max_x >= p[0]) {
                continue;
            }
            let mut t = 0u32;
            if occ.get_lot_tag(&mut t) && t == tag {
                *out_occupant = Some(occ.clone());
            }
        }
        out_occupant.is_some()
    }
}

/// This exists only in Avenue: one change of `lot`, or of `building` on it, for the object mods
/// (`av_mods::site_objects`). Nothing is built unless a mod listens to the kind, so a game without object mods does
/// nothing more here: no allocation, no draw, no change of order.
pub(crate) fn report_object(
    change: avenue_mod_api::ChangeKind,
    lot: &dyn LotInterface,
    building: Option<&Rc<dyn BuildingOccupantInterface>>,
) {
    use av_mods::site_objects;
    use avenue_mod_api::{CellXZ, ObjRef, ObjectKind};
    let kind = if building.is_some() { ObjectKind::Building } else { ObjectKind::Lot };
    if !site_objects::wants_objects(kind) {
        return;
    }
    site_objects::object_changed(|| {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let (live, type_id) = match building {
            Some(b) => (b.as_occupant().creation_serial(), b.get_building_type().cast_unsigned()),
            None => (lot.creation_serial(), lot.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned())),
        };
        site_objects::ObjectChange {
            kind,
            change,
            holder: ObjRef::from_raw(lot.creation_serial()),
            live: ObjRef::from_raw(live),
            type_id,
            cell: CellXZ { x: r.x1.min(r.x2), z: r.y1.min(r.y2) },
        }
    });
}

/// This exists only in Avenue: the building on `lot` is about to go, for the object mods (nothing without one).
pub(crate) fn report_building_removed(lot: &dyn LotInterface) {
    if av_mods::site_objects::wants_objects(avenue_mod_api::ObjectKind::Building)
        && let Some(b) = lot.get_building()
    {
        report_object(avenue_mod_api::ChangeKind::Removed, lot, Some(&b));
    }
}

/// This exists only in Avenue: construction started a building on `lot`. The lot is `Created`, or `Updated` when it
/// already had a saved id (a lot built again), and the building on it is `Created` with the lot's key.
fn report_construction(lot: &Rc<dyn LotInterface>, building: &Rc<dyn BuildingOccupantInterface>) {
    use avenue_mod_api::{ChangeKind, ObjRef, ObjectKind};
    if !av_mods::site_objects::wants_objects(ObjectKind::Lot) {
        return;
    }
    let known = av_mods::site_objects::saved_object_id(ObjRef::from_raw(lot.creation_serial())).is_some();
    report_object(if known { ChangeKind::Updated } else { ChangeKind::Created }, &**lot, None);
    report_object(ChangeKind::Created, &**lot, Some(building));
}

#[cfg(test)]
mod tests {}

#[cfg(test)]
mod tests_object_events;

#[cfg(test)]
mod tests_ctor_and_boundary_rules;

#[cfg(test)]
mod tests_test_condition;

// ---- R-O0-06d: terrain queries, foundations, lot base textures, travel designates ----

/// Zones 0, 11, 12 and 15 (bit mask 0x9801) get no base texture.
/// The cell of the base texture a lot configuration object at world position `pos` lays, or None when that cell is
/// outside the city of `cells_x` x `cells_z` cells. The cell is the position over 16 m, truncated toward zero.
/// Along an axis of at most 256 cells it is kept in a byte as the original keeps it, so a position just past the
/// city's edge can fold back into it; along a giant city's wider axis it keeps its full value.
fn lot_object_texture_cell(pos: &[f32; 3], cells_x: i32, cells_z: i32) -> Option<(u16, u16)> {
    let axis = |p: f32, cells: i32| {
        let c = cvttss2si(p * 0.0625);
        let c = if cells <= 256 { Some(u16::from(c.trunc::<u8>())) } else { u16::try_from(c).ok() }?;
        (i32::from(c) < cells).then_some(c)
    };
    let cx = axis(pos[0], cells_x);
    let cz = axis(pos[2], cells_z);
    Some((cx?, cz?))
}

fn zone_has_no_base_texture(zone: i32) -> bool {
    (zone.cast_unsigned()) <= 15 && (0x9801u32 >> zone) & 1 != 0
}

/// Texture instance bits added by `pick_lot_base_texture_for_lot` for lot conditions 2 to 6.
const CONDITION_TEXTURE_BITS: [u32; 5] = [0x100, 0x100, 0x200, 0x200, 0x200];

/// The building's foundation type property, read by `add_building_foundation`.
const PROP_FOUNDATION_TYPE: u32 = 0x88fc_d877;

/// OccupantInterface type of the lot base textures (`GetFirstOccupantByStandardCityCell` and
/// `GetOccupantsByStandardCityCells` in GetLotBaseTextureOccupant/GetLotBaseTextures).
const OCCUPANT_TYPE_LOT_BASE_TEXTURE: u32 = 0x497f_6d9d;

/// Class ID of the lot base texture occupant.
const CLSID_LOT_BASE_TEXTURE_OCCUPANT: u32 = 0xc97f_987c;

/// Occupant group tested when deciding whether a lot needs an anchor building.
const OCCUPANT_GROUP_ANCHOR: u32 = 0x3000;

/// Type of the lot base texture keys that `pick_lot_base_texture_for_lot` tests in the resource manager.
const LOT_BASE_TEXTURE_KEY_TYPE: u32 = 0x7ab5_0e44;
const LOT_BASE_TEXTURE_KEY_GROUP: u32 = 0x0986_135e;

fn rect0() -> GridRect<i32> {
    GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }
}

/// The vertex walk of the `GridRect`<int> area functions (`GetLowestOrHighestAreaAltitude`,
/// `GetAverageAreaAltitude`, `IsAreaFlat`, `GetAreaAltitudeRange`, GetAreaSlope): x from x1 to x2 + 1
/// and z from y1 to y2 + 1, as the machine code runs it (the first test against `x2 + 1`, the
/// next ones against `x2` before the increment; signed, wrapping). `f` returning false stops the
/// walk (`IsAreaFlat`'s early return), and so does this function.
fn area_vertices(r: &GridRect<i32>, mut f: impl FnMut(i32, i32) -> bool) -> bool {
    let mut x = r.x1;
    if x > r.x2.wrapping_add(1) {
        return true;
    }
    loop {
        let mut z = r.y1;
        if z <= r.y2.wrapping_add(1) {
            loop {
                if !f(x, z) {
                    return false;
                }
                let more = z <= r.y2;
                z = z.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let more = x <= r.x2;
        x = x.wrapping_add(1);
        if !more {
            break;
        }
    }
    true
}

/// Evaluates the response curve through the av_lib response curve. The interface curve keeps only its points. Same approach as in `growth_developer.rs`.
fn lot_dev_curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// Returns 0. A null lot is not checked, and its flags are read directly.
fn update_retaining_walls(lot: Option<&Rc<dyn LotInterface>>) -> i32 {
    let lot = lot.expect("UpdateRetainingWalls(null): the original dereferences the lot");
    ::av_lib::lot_retaining_wall_occupant::LotRetainingWallOccupant::update_retaining_walls(lot);
    0
}

/// Creates a new lot base texture occupant and returns it as a shared reference. The `Rc` handles the reference count, as in `building_development_simulator.rs`. There is no class registry in this port, so both creation paths yield the same new lot base texture occupant.
fn create_lot_base_texture_occupant() -> Rc<dyn LotBaseTextureOccupantInterface> {
    let _ = (CLSID_LOT_BASE_TEXTURE_OCCUPANT, IID_LOT_BASE_TEXTURE_OCCUPANT);
    ::av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new() as Rc<dyn LotBaseTextureOccupantInterface>
}

/// Same object (the original compares the LotInterface* pointers).
fn same_lot(a: &Rc<dyn LotInterface>, b: &Rc<dyn LotInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

impl LotDeveloper {
    /// Collects the base texture occupants in the lot's cells.
    pub fn get_lot_base_textures(
        &self,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        lot: Option<&Rc<dyn LotInterface>>,
    ) -> bool {
        let Some(lot) = lot else { return false };
        let Some(om) = self.occupant_manager.borrow().clone() else { return false };
        let mut r = rect0();
        lot.get_bounding_rect(&mut r);
        om.get_occupants_by_standard_city_cells(
            list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            OCCUPANT_TYPE_LOT_BASE_TEXTURE,
            0xffff_ffff,
        )
    }

    /// Removes each occupant flagged as inserted (flag 1) from the occupant set, then shuts it down. Dropping the list releases its `Rc`s.
    pub fn remove_and_release_occupants(&self, list: &[Rc<dyn OccupantInterface>]) {
        for occ in list {
            if occ.is_flag_set(1) {
                self.occupant_manager_rc().remove_occupant(Some(occ), false, 0);
            }
            occ.shutdown();
        }
    }

    pub fn remove_lot_base_texture(&self, lot: Option<&Rc<dyn LotInterface>>) {
        let mut list = Vec::new();
        if self.get_lot_base_textures(&mut list, lot) {
            self.remove_and_release_occupants(&list);
        }
    }

    /// Picks a random id from the list. Then returns the first id whose high word the resource manager has among these keys, in order: (wealth << 12 | condition bits), (wealth << 12), (condition bits). If none match, returns the id itself.
    pub fn pick_lot_base_texture_for_lot(&self, lot: &dyn LotInterface, ids: &[u32]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let id = ids[s_random_u32(ids.len().trunc::<u32>()) as usize];
        let mut wealth = lot.get_occupant_wealth().0;
        let c = lot.get_condition().0.wrapping_sub(2);
        let cond_bits = if c <= 4 { CONDITION_TEXTURE_BITS[c as usize] } else { 0 };
        if wealth == 0 {
            let bt = lot.get_building_type(false);
            wealth = if bt == 0 { 1 } else { self.bds().get_building_profile(bt.cast_unsigned()).wealth };
        }
        let hi = id & 0xffff_0000;
        let with_wealth = (wealth << 12) | hi;
        let full = with_wealth | cond_bits;
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        let mut key = PersistResourceKey {
            type_id: LOT_BASE_TEXTURE_KEY_TYPE,
            group_id: LOT_BASE_TEXTURE_KEY_GROUP,
            instance_id: full,
        };
        if rm.test_for_key(&key) {
            return full;
        }
        key.instance_id = with_wealth;
        if rm.test_for_key(&key) {
            return with_wealth;
        }
        let cond_only = cond_bits | hi;
        key.instance_id = cond_only;
        if rm.test_for_key(&key) { cond_only } else { id }
    }

    /// The base textures of an empty lot of a textured zone, one per lot cell inside the city, in the order x then z.
    /// See [`Self::set_empty_lot_base_texture`].
    fn empty_lot_base_texture_specs(
        &self,
        lot: &Rc<dyn LotInterface>,
    ) -> Vec<LotBaseTextureOccupant_LotBaseTextureSpecification> {
        let zone = lot.get_zone_type();
        let zm = ctx().zone_manager();
        let color = zm.get_zone_drag_color(zone).cast_unsigned();
        let alpha = zm.get_zone_display_alpha();
        let color_bytes =
            [(color >> 24) as u8, (color >> 16).trunc::<u8>(), (color >> 8).trunc::<u8>(), alpha.trunc::<u8>()];
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let mut r = rect0();
        lot.get_bounding_rect(&mut r);
        let mut check_sides = true;
        if (zone.cast_unsigned()).wrapping_sub(7) <= 2 {
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            check_sides = (sx ^ 1 | sz ^ 1) != 0;
        }
        let same = |n: Option<Rc<dyn LotInterface>>| n.is_some_and(|n| same_lot(&n, lot));
        let mut specs = Vec::new();
        if r.x1 <= r.x2 {
            let mut x = r.x1;
            loop {
                let mut z = r.y1;
                if z <= r.y2 {
                    let x_edge = x <= 0 || x > cx;
                    let x_inner = x > -2 && x < cx.wrapping_sub(1);
                    loop {
                        if (x.cast_unsigned()) < self.city_cells_x().cast_unsigned()
                            && (z.cast_unsigned()) < self.city_cells_z().cast_unsigned()
                        {
                            let mut bt = [1i32; 4];
                            if check_sides {
                                let lm = self.lot_manager_rc();
                                let n = if z > 0 && z <= cz { lm.get_lot(x, z - 1, false) } else { None };
                                if same(n) {
                                    bt[0] = 0;
                                } else if lot.get_facing() == 0 {
                                    bt[0] = 2;
                                }
                                let n =
                                    if z >= -1 && z < cz.wrapping_sub(1) { lm.get_lot(x, z + 1, false) } else { None };
                                if same(n) {
                                    bt[2] = 0;
                                } else if lot.get_facing() == 2 {
                                    bt[2] = 2;
                                }
                                let n = if x_edge { None } else { lm.get_lot(x.wrapping_sub(1), z, false) };
                                if same(n) {
                                    bt[3] = 0;
                                } else if lot.get_facing() == 3 {
                                    bt[3] = 2;
                                }
                                let n = if x_inner { lm.get_lot(x + 1, z, false) } else { None };
                                if same(n) {
                                    bt[1] = 0;
                                } else if lot.get_facing() == 1 {
                                    bt[1] = 2;
                                }
                            } else {
                                bt = [0; 4];
                            }
                            let b = LotDeveloper_BoundaryType { v0: bt[0], v1: bt[1], v2: bt[2], v3: bt[3] };
                            let (mut tex, mut rot, mut flip) = (0u32, 0u8, false);
                            self.get_boundary_lot_texture(&b, &mut tex, &mut rot, &mut flip);
                            let spec = LotBaseTextureOccupant_LotBaseTextureSpecification {
                                texture_id: tex.cast_signed(),
                                rotation: rot.cast_signed(),
                                flip: u8::from(flip),
                                field_48: color_bytes,
                                field_4c: [3, 0xff],
                                ..Default::default()
                            };
                            // The city check above keeps the cell inside the city, so it fits in 16 bits.
                            specs.push(spec.at_cell(x.trunc::<u16>(), z.trunc::<u16>()));
                        }
                        let more = z < r.y2;
                        z = z.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < r.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        specs
    }

    /// The tail `SetEmptyLotBaseTexture` and `SetNormalLotBaseTexture` share: the lot's base texture
    /// occupant (created), its specification, and `MoveOccupant` + message when inserted, else
    /// `InsertOccupant`.
    fn apply_lot_base_texture_specs(
        &self,
        lot: &Rc<dyn LotInterface>,
        specs: &[LotBaseTextureOccupant_LotBaseTextureSpecification],
    ) {
        let mut t = None;
        if !self.get_lot_base_texture_occupant(Some(lot), &mut t, true) {
            return;
        }
        let t = t.expect("GetLotBaseTextureOccupant true without the occupant");
        t.set_texture_specification(specs, None);
        let o = t.as_occupant().expect("cISC4LotBaseTextureOccupant::AsOccupant null (the original crashes)");
        let om = self.occupant_manager_rc();
        if o.is_flag_set(1) {
            om.move_occupant(Some(&o), false);
            o.post_occupant_message(<msg::OccupantChanged as MessageId>::ID, 0);
        } else {
            om.insert_occupant(Some(&o), 0);
        }
    }
}

#[cfg(test)]
mod tests_helpers;

#[cfg(test)]
mod tests_abandon;

#[cfg(test)]
mod tests_corrupt_saved_buildings {
    use super::*;
    use av_testkit::dat::BytesRecord;

    /// A saved building count beyond any real city is rejected before the list is allocated.
    #[test]
    fn huge_saved_building_count_is_rejected() {
        let mut b = 1u16.to_le_bytes().to_vec();
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&1f32.to_le_bytes());
        b.extend_from_slice(&1f32.to_le_bytes());
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        let s = BytesRecord::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, b);
        let d = LotDeveloper::new();
        assert!(!Serializable::read(&*d, &*s));
        assert!(d.buildings.borrow().is_empty());
    }
}

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_giant_base_textures;
