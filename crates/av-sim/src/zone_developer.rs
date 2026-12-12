//! Initializer for the lot filter. Header constants used by this file are kept once, where their header types live, rather than copied here.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use ::av_lib::load_save_help::{LoadError, read_u32_checked};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_iface::*;
use framework::random::Random;

use crate::lot_configuration_filter::LotConfigurationFilter;

/// Salt `XORed` into the random seed. When the calendar's julian day is 0, the salt alone is used as the seed.
pub const ZONE_DEVELOPER_RANDOM_SALT: u32 = 0x8c09_c68a;

/// Process-wide random source for zone development, seeded from the local wall clock (month, day, year, and seconds since Julian day 0, as a program-start generator), `XORed` with the salt.
/// Seeded on first use or in `global_init` rather than when the image loads. The seed is still the wall clock.
pub static RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), ZONE_DEVELOPER_RANDOM_SALT)).game_static())
});

/// Static initializer: sets the header constants, then seeds the shared random source.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}

/// A lot configuration filter for a zone: the base `LotConfigurationFilter`, plus the zone's
/// purpose, wealth and highest growth stage.
/// Built inline by `ZoneDeveloper`, with no separate constructor.
pub struct ZoneDeveloperLotFilter {
    /// The lot configuration filter this object extends. Its reference count is this object's.
    pub base: LotConfigurationFilter,
    /// The purpose type that the purpose compatibility check wants.
    pub purpose_type: i32,
    /// The wealth type that the wealth compatibility check wants.
    pub wealth_type: i32,
    /// The highest growth stage accepted.
    pub max_growth_stage: i32,
}

impl ZoneDeveloperLotFilter {
    /// The inlined construction: `LotConfigurationFilter()` and the three fields.
    pub fn new(purpose_type: i32, wealth_type: i32, max_growth_stage: i32) -> Rc<Self> {
        Rc::new(Self {
            base: LotConfigurationFilter { ref_count: framework::refcount::RefCount::new(0) },
            purpose_type,
            wealth_type,
            max_growth_stage,
        })
    }
}

impl Drop for ZoneDeveloperLotFilter {
    /// Nothing to release.
    fn drop(&mut self) {}
}

impl Object for ZoneDeveloperLotFilter {
    // Querying for the subclass's own interface, or for the lot configuration filter interface, returns `this` with an added reference. AddRef and Release are the base's, and the count is not behaviour, so the trait defaults apply.
    framework::interfaces! { ZoneDeveloperLotFilter {
        dyn Object,
        dyn LotConfigurationFilterInterface,
    } }
}

impl LotConfigurationFilterInterface for ZoneDeveloperLotFilter {
    /// A lot configuration is included when it is compatible with the purpose type, then with the wealth type, and its growth stage, read as an unsigned byte, is at most 20. The configuration is not checked for null.
    fn is_lot_configuration_included(&self, candidate: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        let config = candidate.expect("null cISC4LotConfiguration (the original crashes)");
        if !config.is_compatible_with_purpose_type(self.purpose_type) {
            return false;
        }
        if !config.is_compatible_with_wealth_type(self.wealth_type) {
            return false;
        }
        self.max_growth_stage >= i32::from(config.get_growth_stage().trunc::<u8>())
    }
}

// ---------------------------------------------------------------------------------------------
// ZoneDeveloper (R-O1-04a: the object, COM plumbing, Init/Shutdown, the boundary rules, the lot
// remnants and the street connections; the other methods are R-O1-04b..e and stay `todo!`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use ::av_lib::sim_grid::SimGrid;
use framework::libcxx::ByAddress;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::safe_list::SafeList;

/// Lot grid indexed `[x][z]`.
type LotMap = Vec<Vec<Option<Rc<dyn LotInterface>>>>;
/// Lot sizes per zone type, wealth type and demand type.
type LotSizeMap = BTreeMap<i32, BTreeMap<i32, BTreeMap<i32, BTreeSet<(u8, u8)>>>>;
/// Map from a point to a point and an integer.
type CellMap = BTreeMap<(i32, i32), (GridPoint<i32>, i32)>;

/// Message ids this component subscribes to on init and unsubscribes from on shutdown.
pub const ZONE_DEVELOPER_NOTIFICATIONS: Subscriptions =
    subscriptions![msg::OccupantInserted, msg::CityPostInit, msg::ViewChanged];
/// Cheat ids for the plop-all-lots and plop-all-buildings commands.
pub const CHEAT_PLOP_ALL_LOTS: u32 = 0x8929_e68e;
pub const CHEAT_PLOP_ALL_BUILDINGS: u32 = 0x4ab5_69c9;
/// Name the plop-all-lots cheat is registered under. The plop-all-buildings cheat uses `PlopAllBuildings`.
pub const CHEAT_PLOP_ALL_LOTS_STRING: &str = "PlopAllLots";
pub const CHEAT_PLOP_ALL_BUILDINGS_STRING: &str = "PlopAllBuildings";
/// Instance id set on the maximum capacity grid.
pub const MAXIMUM_CAPACITY_GRID_ID: u32 = 0x69d5_c456;
/// The message target 2 interface's ID. The interface lookup returns the message target 2 base of
/// the object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface id queried to get a network occupant from an occupant. The interface crate has no named constant for it.
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// Occupant type the network lookup asks the occupant manager for.
pub const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;
/// `ExistsNetworkOfType` mask of `CreateLotToFaceRoad` (3145): road, street, avenue, one-way, dirt.
pub const FACE_ROAD_NETWORK_MASK: u32 = 0xc49;
/// `GetNetwork` mask of `ConnectRoadToAnyAdjacentStreets` (3081).
pub const ADJACENT_STREET_NETWORK_MASK: u32 = 0xc09;
/// `ExistsNetworkOfType` mask of `CanCreateLotOnCell` (8015).
pub const LOT_CELL_NETWORK_MASK: u32 = 0x1f4f;

/// Set once when init runs. Nothing reads it.
pub static STATIC_INITIALIZED: AtomicBool = AtomicBool::new(false);

const NET_ROAD: NetworkManager_eNetworkType = NetworkManager_eNetworkType(0);
const NET_STREET: NetworkManager_eNetworkType = NetworkManager_eNetworkType(3);
const NET_ONE_WAY_ROAD: NetworkManager_eNetworkType = NetworkManager_eNetworkType(10);
const NET_DIRT_ROAD: NetworkManager_eNetworkType = NetworkManager_eNetworkType(11);

/// Boundary lot texture rule, eight bytes per map entry: a texture, then a rotation and a flip flag, stored together as a 16-bit value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoundaryLotTextureRule {
    pub texture: u32,
    pub rotation: u8,
    pub flip: bool,
}

/// `InitBoundaryRules`' table in its store order: (key, texture, rotation, flip).
const BOUNDARY_RULES: &[(i32, u32, u8, bool)] = &[
    (0, 12288, 0, false),
    (4096, 8192, 0, false),
    (256, 8192, 1, false),
    (16, 8192, 2, false),
    (1, 8192, 3, false),
    (8192, 9728, 0, false),
    (512, 9728, 1, false),
    (32, 9728, 2, false),
    (2, 9728, 3, false),
    (4352, 8448, 1, false),
    (272, 8448, 2, false),
    (17, 8448, 3, false),
    (4097, 8448, 0, false),
    (4608, 9216, 1, false),
    (288, 9216, 2, false),
    (18, 9216, 3, false),
    (8193, 9216, 0, false),
    (8448, 9216, 0, true),
    (528, 9216, 3, true),
    (33, 9216, 2, true),
    (4098, 9216, 1, true),
    (4112, 9472, 0, false),
    (257, 9472, 1, false),
    (4128, 10496, 2, false),
    (258, 10496, 3, false),
    (8208, 10496, 0, false),
    (513, 10496, 1, false),
    (4368, 8704, 1, false),
    (273, 8704, 2, false),
    (4113, 8704, 3, false),
    (4353, 8704, 0, false),
    (4384, 9984, 2, false),
    (274, 9984, 3, false),
    (8209, 9984, 0, false),
    (4609, 9984, 1, false),
    (4624, 10240, 1, false),
    (289, 10240, 2, false),
    (4114, 10240, 3, false),
    (8449, 10240, 0, false),
    (8464, 9984, 0, true),
    (529, 9984, 3, true),
    (4129, 9984, 2, true),
    (4354, 9984, 1, true),
    (4370, 8960, 3, false),
    (8465, 8960, 0, false),
    (4625, 8960, 1, false),
    (4385, 8960, 2, false),
];

/// Plain-data core of [`ZoneDeveloper`]: every field is owned data with no `Cell`, `RefCell` or COM pointer, so the
/// whole struct is `Send + Sync`. The shell keeps it behind one `RefCell` and only ever borrows it for a single access.
pub struct ZoneDeveloperState {
    /// Whether initialization has finished.
    pub initialized: bool,
    /// Checked by the message handler. Set when a save is read.
    pub loaded_from_save: u8,
    /// The city's `CellCountX`.
    pub city_cells_x: i32,
    /// The city's `CellCountZ`.
    pub city_cells_z: i32,
    /// Zeroed by the constructor and never read.
    pub unused_e8: u64,
    pub unused_f0: u64,
    /// A map from zone type to a map from wealth type to a map from demand type to a set of pairs
    /// of u8 values.
    pub lot_sizes: LotSizeMap,
    /// Set by the second constructor.
    pub lot_size_x: u32,
    /// Set by the second constructor.
    pub lot_size_z: u32,
    /// Set by the first constructor.
    pub size_threshold_low: u32,
    /// Set by the third constructor.
    pub size_threshold_high: u32,
    /// Set by the sixth constructor.
    pub rows_between_cross_streets: i32,
    /// Flags. Their values per constructor are 0, 1, 1, 0 and 0.
    pub flags_12c: u8,
    pub not_highlighting: u8,
    pub lay_streets: u8,
    pub swap_layout: u8,
    pub single_lot_mode: u8,
    /// The zone type being developed, as used when checking whether a lot can be created on a cell
    /// and when creating lot remnants.
    pub zone_type: i32,
    /// The `CellRegion<int>` being zoned (null outside OnZone/HighlightParcels/
    /// `SimpleParcellize`). Unlike the original game, this is a copy of the region, not a pointer
    /// to the caller's.
    pub zone_region: Option<CellRegion<i32>>,
    /// The `GridPoint<int>` used by `HighlightParcels` (null outside it).
    /// Unlike the original game, this is a copy of the point, not a pointer to the caller's
    /// (R-O1-04d).
    pub highlight_point: Option<GridPoint<i32>>,
    /// Opaque in sc4skel.
    pub boundary_cost_0: u32,
    pub boundary_cost_1: i32,
    pub boundary_cost_2: i32,
    pub boundary_cost_3: i32,
    /// Four boundary condition slots, filled by the boundary examination.
    pub boundary_conditions: [i32; 4],
    pub outer_side: i32,
    pub inner_side: i32,
    /// The draw context's `draw_context_value` (set during Init and `DoMessage`).
    pub draw_context_value: i32,
    /// Map from a point to a point and an integer, ordered by x then y as signed integers, which is the same as tuple order.
    pub cells_178: CellMap,
    /// Same type as `cells_178`.
    pub cells_190: CellMap,
    /// A map from int to `BoundaryLotTextureRule`.
    pub boundary_rules: BTreeMap<i32, BoundaryLotTextureRule>,
    /// Fallback texture, rotation and flip, used by `GetBoundaryLotTexture`.
    pub fallback_texture: u32,
    pub fallback_rotation: u8,
    pub fallback_flip: u8,
}

impl ZoneDeveloperState {
    /// The state a freshly constructed developer starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            loaded_from_save: 0,
            city_cells_x: 0,
            city_cells_z: 0,
            unused_e8: 0,
            unused_f0: 0,
            lot_sizes: BTreeMap::new(),
            lot_size_x: 2,
            lot_size_z: 2,
            size_threshold_low: 1,
            size_threshold_high: 3,
            rows_between_cross_streets: 6,
            flags_12c: 0,
            not_highlighting: 1,
            lay_streets: 1,
            swap_layout: 0,
            single_lot_mode: 0,
            zone_type: 0,
            zone_region: None,
            highlight_point: None,
            boundary_cost_0: 0,
            boundary_cost_1: 0,
            boundary_cost_2: 0,
            boundary_cost_3: 0,
            boundary_conditions: [0; 4],
            outer_side: 0,
            inner_side: 0,
            draw_context_value: 0,
            cells_178: BTreeMap::new(),
            cells_190: BTreeMap::new(),
            boundary_rules: BTreeMap::new(),
            fallback_texture: 0,
            fallback_rotation: 0,
            fallback_flip: 0,
        }
    }
}

impl Default for ZoneDeveloperState {
    fn default() -> Self {
        Self::new()
    }
}

/// The zone developer. Its bases are the zone developer interface, the lot manager interface,
/// the message target 2 interface and the serializable interface.
pub struct ZoneDeveloper {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The reference count. Release compares it as a signed value.
    ref_count: framework::refcount::RefCount,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<ZoneDeveloperState>,
    /// A shared reference to the message server.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// A shared reference to the 3D renderer.
    pub renderer: RefCell<Option<Rc<dyn av_iface::Render3DInterface>>>,
    /// A shared reference to the building development simulator.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// A shared reference to the city.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// A shared reference to the occupant manager.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// A shared reference to the terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The terrain view, read by the message handler.
    pub terrain_view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// A shared reference to the traffic simulator.
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    /// A shared reference to the zone manager.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// The network tool of type 11, used by the message handler.
    pub dirt_road_tool: RefCell<Option<Rc<dyn NetworkToolInterface>>>,
    /// The network tool of type 3, for streets, used by the message handler.
    pub street_tool: RefCell<Option<Rc<dyn NetworkToolInterface>>>,
    /// The network tool of type 0, for roads, used by the message handler.
    pub road_tool: RefCell<Option<Rc<dyn NetworkToolInterface>>>,
    /// A shared reference to the lot developer.
    pub lot_developer: RefCell<Option<Rc<dyn LotDeveloperInterface>>>,
    /// A two-dimensional list of lots, indexed `[x][z]`.
    pub lot_map: RefCell<LotMap>,
    /// The list of lots, as an `SafeList`: the list itself, its iterators and the count
    /// (lotCount).
    pub lots: SafeList<ByAddress<Rc<dyn LotInterface>>>,
    /// A simulation grid of unsigned 16-bit values, created during initialization.
    pub maximum_capacity_grid: RefCell<Option<Rc<dyn SimGridInterface<u16>>>>,
}

/// Generates the by-value getter and the `put_` setter of every plain `Copy` field of the state, so no borrow
/// guard ever escapes a call.
macro_rules! zone_state_accessors {
    ($($f:ident, $put:ident: $ty:ty;)*) => {
        impl ZoneDeveloper {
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
zone_state_accessors! {
    initialized, put_initialized: bool;
    loaded_from_save, put_loaded_from_save: u8;
    city_cells_x, put_city_cells_x: i32;
    city_cells_z, put_city_cells_z: i32;
    unused_e8, put_unused_e8: u64;
    unused_f0, put_unused_f0: u64;
    lot_size_x, put_lot_size_x: u32;
    lot_size_z, put_lot_size_z: u32;
    size_threshold_low, put_size_threshold_low: u32;
    size_threshold_high, put_size_threshold_high: u32;
    rows_between_cross_streets, put_rows_between_cross_streets: i32;
    flags_12c, put_flags_12c: u8;
    not_highlighting, put_not_highlighting: u8;
    lay_streets, put_lay_streets: u8;
    swap_layout, put_swap_layout: u8;
    single_lot_mode, put_single_lot_mode: u8;
    zone_type, put_zone_type: i32;
    highlight_point, put_highlight_point: Option<GridPoint<i32>>;
    boundary_cost_0, put_boundary_cost_0: u32;
    boundary_cost_1, put_boundary_cost_1: i32;
    boundary_cost_2, put_boundary_cost_2: i32;
    boundary_cost_3, put_boundary_cost_3: i32;
    boundary_conditions, put_boundary_conditions: [i32; 4];
    outer_side, put_outer_side: i32;
    inner_side, put_inner_side: i32;
    draw_context_value, put_draw_context_value: i32;
    fallback_texture, put_fallback_texture: u32;
    fallback_rotation, put_fallback_rotation: u8;
    fallback_flip, put_fallback_flip: u8;
}

/// Generates the shared and mutable guard accessors of the collection fields of the state. A guard must be dropped
/// before any other state accessor is called.
macro_rules! zone_state_guards {
    ($($f:ident, $f_mut:ident: $ty:ty;)*) => {
        impl ZoneDeveloper {
            $(
                pub fn $f(&self) -> std::cell::Ref<'_, $ty> {
                    std::cell::Ref::map(self.st.borrow(), |s| &s.$f)
                }
                pub fn $f_mut(&self) -> std::cell::RefMut<'_, $ty> {
                    std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.$f)
                }
            )*
        }
    };
}
zone_state_guards! {
    lot_sizes, lot_sizes_mut: LotSizeMap;
    zone_region, zone_region_mut: Option<CellRegion<i32>>;
    cells_178, cells_178_mut: CellMap;
    cells_190, cells_190_mut: CellMap;
    boundary_rules, boundary_rules_mut: BTreeMap<i32, BoundaryLotTextureRule>;
}

/// The draw context value a `ViewChanged` message carries: data slot 2 holds the address of the sender's `i32`.
fn draw_context_value_of(msg: &MessageRef) -> i32 {
    let p = msg.get_data(2).wrap::<usize>() as *const i32;
    assert!(!p.is_null(), "GetVoid2 null (the original dereferences it)");
    // SAFETY: this is the one place the message protocol forces a raw read. `p` is non-null (asserted above); the
    // sender of `ViewChanged` stores the address of an `i32` that lives on its stack for the whole synchronous
    // dispatch, and the value is copied out before this function returns, so no reference outlives the call.
    unsafe { p.read_unaligned() }
}

/// spMS2 as the MessageServer2Interface it holds.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The renderer's `GetDrawContext()` and the int at the context's `draw_context_value` (`f4[4]`),
/// or 0 without a context.
fn renderer_draw_context_f14(r: &dyn av_iface::Render3DInterface) -> i32 {
    match r.get_draw_context() {
        None => 0,
        Some(dc) => dc.view_params.get()[4].cast_signed(),
    }
}

/// When the command center is present and debug functions are on, registers the plop-all-lots cheat as `PlopAllLots` and subscribes to its notification, then does the same for `PlopAllBuildings`.
/// The target is normally available. The weak reference only fails to upgrade while the object is being dropped, and then the notifications are skipped.
fn ccm_register_plop_cheats(target: Option<&TargetRef>) {
    let ccm = ctx().ccm();
    for (id, code) in
        [(CHEAT_PLOP_ALL_LOTS, CHEAT_PLOP_ALL_LOTS_STRING), (CHEAT_PLOP_ALL_BUILDINGS, CHEAT_PLOP_ALL_BUILDINGS_STRING)]
    {
        ccm.register_cheat_code(id, code);
        if let Some(t) = target {
            ccm.add_notification2(t, id);
        }
    }
}

/// When the command center is present, removes the notification and unregisters the plop-all-lots cheat, then does the same for plop-all-buildings.
fn ccm_unregister_plop_cheats(target: Option<&TargetRef>) {
    let ccm = ctx().ccm();
    for id in [CHEAT_PLOP_ALL_LOTS, CHEAT_PLOP_ALL_BUILDINGS] {
        if let Some(t) = target {
            ccm.remove_notification2(t, id);
        }
        ccm.unregister_cheat_code(id);
    }
}

/// What the lot remnant helpers need from the zone developer: city size, zone type, whether a network of a type exists, lot creation if possible, and the cell check.
/// The zone developer implements this trait; tests can supply a fake.
pub trait LotRemnantsHost {
    fn city_cell_counts(&self) -> (i32, i32);
    fn current_zone_type(&self) -> i32;
    fn exists_network_of_type_virtual(&self, x: i32, z: i32, mask: u32) -> bool;
    fn create_lot_if_possible_virtual(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool;
    fn can_create_lot_on_cell_direct(&self, x: i32, z: i32, ignore_zone: bool, ignore_water: bool) -> i32;
}

/// With no facing list yet, fills four entries, each a random direction turned by one step from the previous (3 wraps to 0).
/// Then, in list order, the first side with a road along it wins: 0 is the row at z-1 (needs z > 0 and w > 0), 1 the column at x+w (needs x+w < the cell count in X and h > 0), 2 the row at z+h (needs z+h < the cell count in Z and w > 0), 3 the column at x-1 (needs x > 0 and h > 0). If none has a road (road mask 0xc49), the first entry is used.
/// The lot creation check decides whether the lot is made.
pub fn create_lot_to_face_road<H: LotRemnantsHost + ?Sized>(
    this: &H,
    x: i32,
    z: i32,
    w: i32,
    h: i32,
    facings: &mut Vec<i32>,
    lot: &mut Option<Rc<dyn LotInterface>>,
) -> bool {
    if facings.is_empty() {
        let mut f = RANDOM.lock().unwrap().random_uint32_uniform(4).cast_signed();
        for _ in 0..4 {
            facings.push(f);
            f = if f > 2 { 0 } else { f + 1 };
        }
    }
    let (cells_x, cells_z) = this.city_cell_counts();
    let x2 = x.wrapping_add(w);
    let z2 = z.wrapping_add(h);
    let mut chosen = None;
    'sides: for &f in facings.iter() {
        match f {
            0 if z > 0 && w > 0 => {
                let mut i = x;
                loop {
                    if this.exists_network_of_type_virtual(i, z - 1, FACE_ROAD_NETWORK_MASK) {
                        chosen = Some(0);
                        break 'sides;
                    }
                    i = i.wrapping_add(1);
                    if i >= x2 {
                        break;
                    }
                }
            }
            1 if x2 < cells_x && h > 0 => {
                let mut j = z;
                loop {
                    if this.exists_network_of_type_virtual(x2, j, FACE_ROAD_NETWORK_MASK) {
                        chosen = Some(1);
                        break 'sides;
                    }
                    j = j.wrapping_add(1);
                    if j >= z2 {
                        break;
                    }
                }
            }
            2 if z2 < cells_z && w > 0 => {
                let mut i = x;
                loop {
                    if this.exists_network_of_type_virtual(i, z2, FACE_ROAD_NETWORK_MASK) {
                        chosen = Some(2);
                        break 'sides;
                    }
                    i = i.wrapping_add(1);
                    if i >= x2 {
                        break;
                    }
                }
            }
            3 if x > 0 && h > 0 => {
                let mut j = z;
                loop {
                    if this.exists_network_of_type_virtual(x - 1, j, FACE_ROAD_NETWORK_MASK) {
                        chosen = Some(3);
                        break 'sides;
                    }
                    j = j.wrapping_add(1);
                    if j >= z2 {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let facing = chosen.unwrap_or(facings[0]);
    this.create_lot_if_possible_virtual(x, z, w, h, facing, lot)
}

/// One `CreateLotToFaceRoad` of a run in `CreateLotRemnants`, the lot released right after.
fn remnant_lot<H: LotRemnantsHost + ?Sized>(this: &H, x: i32, z: i32, w: i32, h: i32, facings: &mut Vec<i32>) -> bool {
    let mut lot = None;
    create_lot_to_face_road(this, x, z, w, h, facings, &mut lot)
}

/// Zone types 7 to 9 are split into 1x1 lots, one per cell, row by row, each with a fresh random facing; returns true.
/// Otherwise the facing sets the scan: 0 scans columns with z increasing, 2 columns with z decreasing, 3 rows with x increasing, 1 rows with x decreasing. Runs of cells where the cell check returns 8 (with neither flag set) become one lot each, one wide or one deep, and any other answer ends a run.
/// Returns the last face-road result, or false if none was made or the facing is not one of the four.
pub fn create_lot_remnants<H: LotRemnantsHost + ?Sized>(this: &H, x: i32, z: i32, w: i32, h: i32, facing: i32) -> bool {
    if (this.current_zone_type().cast_unsigned()).wrapping_sub(7) <= 2 {
        if h <= 0 {
            return true;
        }
        let mut row_z = z;
        for _ in 0..h {
            for i in 0..w {
                let mut facings = Vec::new();
                remnant_lot(this, x.wrapping_add(i), row_z, 1, 1, &mut facings);
            }
            row_z = row_z.wrapping_add(1);
        }
        return true;
    }
    let mut last = false;
    let mut facings = vec![facing];
    match facing {
        0 => {
            let mut col_x = x;
            for _ in 0..w.max(0) {
                if h > 0 {
                    let mut start = z;
                    let mut run = 0;
                    for j in 0..h {
                        if this.can_create_lot_on_cell_direct(col_x, z.wrapping_add(j), false, false) == 8 {
                            run += 1;
                        } else if run > 0 {
                            last = remnant_lot(this, col_x, start, 1, run, &mut facings);
                            start = z.wrapping_add(j).wrapping_add(1);
                            run = 0;
                        } else {
                            start = start.wrapping_add(1);
                        }
                    }
                    if run > 0 {
                        last = remnant_lot(this, col_x, start, 1, run, &mut facings);
                    }
                }
                col_x = col_x.wrapping_add(1);
            }
        }
        2 => {
            let top = z.wrapping_add(h).wrapping_sub(1);
            let mut col_x = x;
            for _ in 0..w.max(0) {
                if h > 0 {
                    let mut cur = top;
                    let mut end = cur;
                    let mut run = 0;
                    for _ in 0..h {
                        if this.can_create_lot_on_cell_direct(col_x, cur, false, false) == 8 {
                            run += 1;
                        } else if run > 0 {
                            let start = end.wrapping_add(1).wrapping_sub(run);
                            last = remnant_lot(this, col_x, start, 1, run, &mut facings);
                            end = cur.wrapping_sub(1);
                            run = 0;
                        } else {
                            end = end.wrapping_sub(1);
                        }
                        cur = cur.wrapping_sub(1);
                    }
                    if run > 0 {
                        let start = end.wrapping_add(1).wrapping_sub(run);
                        last = remnant_lot(this, col_x, start, 1, run, &mut facings);
                    }
                }
                col_x = col_x.wrapping_add(1);
            }
        }
        3 => {
            let mut row_z = z;
            for _ in 0..h.max(0) {
                if w > 0 {
                    let mut start = x;
                    let mut run = 0;
                    for i in 0..w {
                        if this.can_create_lot_on_cell_direct(x.wrapping_add(i), row_z, false, false) == 8 {
                            run += 1;
                        } else if run > 0 {
                            last = remnant_lot(this, start, row_z, run, 1, &mut facings);
                            start = x.wrapping_add(i).wrapping_add(1);
                            run = 0;
                        } else {
                            start = start.wrapping_add(1);
                        }
                    }
                    if run > 0 {
                        last = remnant_lot(this, start, row_z, run, 1, &mut facings);
                    }
                }
                row_z = row_z.wrapping_add(1);
            }
        }
        1 => {
            let right = x.wrapping_add(w).wrapping_sub(1);
            let mut row_z = z;
            for _ in 0..h.max(0) {
                if w > 0 {
                    let mut cur = right;
                    let mut end = cur;
                    let mut run = 0;
                    for _ in 0..w {
                        if this.can_create_lot_on_cell_direct(cur, row_z, false, false) == 8 {
                            run += 1;
                        } else if run > 0 {
                            let start = end.wrapping_add(1).wrapping_sub(run);
                            last = remnant_lot(this, start, row_z, run, 1, &mut facings);
                            end = cur.wrapping_sub(1);
                            run = 0;
                        } else {
                            end = end.wrapping_sub(1);
                        }
                        cur = cur.wrapping_sub(1);
                    }
                    if run > 0 {
                        let start = end.wrapping_add(1).wrapping_sub(run);
                        last = remnant_lot(this, start, row_z, run, 1, &mut facings);
                    }
                }
                row_z = row_z.wrapping_add(1);
            }
        }
        _ => {}
    }
    last
}

/// A network occupant is connectable if it is a street or dirt road, but not a one-way road or a road.
pub fn is_connectable(n: &dyn NetworkOccupantInterface) -> bool {
    if !n.is_of_type(NET_STREET) && !n.is_of_type(NET_DIRT_ROAD) {
        return false;
    }
    if n.is_of_type(NET_ONE_WAY_ROAD) {
        return false;
    }
    !n.is_of_type(NET_ROAD)
}

impl ZoneDeveloper {
    /// Builds a developer with its fields zeroed and its lists, maps and lot count empty.
    /// Several numeric fields start at fixed values (2, 2, 1, 3, 6, then 0, 1, 1, 0, 0 in order); the rest are zero.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(ZoneDeveloperState::new()),
            ms2: RefCell::new(None),
            renderer: RefCell::new(None),
            building_development_sim: RefCell::new(None),
            city: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            terrain: RefCell::new(None),
            terrain_view: RefCell::new(None),
            traffic_sim: RefCell::new(None),
            zone_manager: RefCell::new(None),
            dirt_road_tool: RefCell::new(None),
            street_tool: RefCell::new(None),
            road_tool: RefCell::new(None),
            lot_developer: RefCell::new(None),
            lot_map: RefCell::new(Vec::new()),
            lots: SafeList::default(),
            maximum_capacity_grid: RefCell::new(None),
        })
    }

    /// The message target subobject that the notifications go to.
    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|m| m as TargetRef)
    }

    /// Fills the boundary rule table with 47 entries, each a texture, rotation and flip flag.
    pub fn init_boundary_rules(&self) {
        let mut m = self.boundary_rules_mut();
        for &(key, texture, rotation, flip) in BOUNDARY_RULES {
            m.insert(key, BoundaryLotTextureRule { texture, rotation, flip });
        }
    }

    /// Deletes every lot in the lot map, scanning x then z. Each row's length is read at its start, and cells are read fresh since deleting clears them.
    pub fn clear_lot_map(&self) {
        let rows = self.lot_map.borrow().len().trunc::<i32>();
        for x in 0..rows.max(0).wrap::<usize>() {
            let cells = self.lot_map.borrow()[x].len().trunc::<i32>();
            for z in 0..cells.max(0).wrap::<usize>() {
                let lot = self.lot_map.borrow()[x][z].clone();
                if let Some(lot) = lot {
                    LotManager::delete_lot(self, Some(&lot));
                }
            }
        }
    }

    /// With the flag clear, a cell in the first cell set hides the lot map, and the answer comes from the lot lookup without creating one. A cell in the second cell set counts as a lot.
    pub fn does_cell_have_lot(&self, x: i32, z: i32) -> bool {
        let key = (x, z);
        if self.not_highlighting() == 0 {
            let hidden = self.cells_190().contains_key(&key);
            if !hidden && LotManager::get_lot(self, x, z, false).is_some() {
                return true;
            }
        } else if LotManager::get_lot(self, x, z, false).is_some() {
            return true;
        }
        if self.not_highlighting() != 0 {
            return false;
        }
        self.cells_178().contains_key(&key)
    }

    /// Returns a code: 0 outside the city or outside the zone region; unless `ignore_water`, 1 on water; with the zone flag set and not `ignore_zone`, 2 when the zone type does not match (or, when that is 0, the cell is not an RCI zone); 3 on a network (road mask 0x1f4f); otherwise 8 when the cell has no lot, 7 when it does.
    pub fn can_create_lot_on_cell(&self, x: i32, z: i32, ignore_zone: bool, ignore_water: bool) -> i32 {
        if x < 0 || z < 0 || self.city_cells_x() <= x || self.city_cells_z() <= z {
            return 0;
        }
        if let Some(r) = self.zone_region().as_ref() {
            let dx = x.wrapping_sub(r.bounds.x1).cast_unsigned();
            let dy = z.wrapping_sub(r.bounds.y1).cast_unsigned();
            if !r.is_cell_set(dx, dy) {
                return 0;
            }
        }
        if !ignore_water && ZoneDeveloperInterface::is_cell_water(self, x, z) {
            return 1;
        }
        if self.not_highlighting() != 0 && !ignore_zone {
            let zm = self.zone_manager.borrow().clone().expect("this+0x70 (a null call in the original)");
            let zt = zm.get_zone_type(x, z);
            if self.zone_type() == 0 {
                if !zm.is_rci_zone(zt) {
                    return 2;
                }
            } else if zt != self.zone_type() {
                return 2;
            }
        }
        if ZoneDeveloperInterface::exists_network_of_type(self, x, z, LOT_CELL_NETWORK_MASK) {
            return 3;
        }
        8 - i32::from(self.does_cell_have_lot(x, z))
    }

    /// Method form of [`create_lot_to_face_road`].
    pub fn create_lot_to_face_road(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facings: &mut Vec<i32>,
        lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        create_lot_to_face_road(self, x, z, w, h, facings, lot)
    }

    /// Method form of [`create_lot_remnants`].
    pub fn create_lot_remnants(&self, x: i32, z: i32, w: i32, h: i32, facing: i32) -> bool {
        create_lot_remnants(self, x, z, w, h, facing)
    }

    /// Looks at the occupants on the cell of the network type and returns the first whose network occupant has any of the given flags.
    /// The occupant list is released on every return path. The `Rc` keeps the returned occupant alive.
    pub fn get_network(&self, x: i32, z: i32, mask: u32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let om = self.occupant_manager.borrow().clone().expect("this+0x50 (a null call in the original)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let cell = [x, z];
        om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&cell),
            Some(&cell),
            NETWORK_OCCUPANT_TYPE,
            0xffff_ffff,
        );
        let mut found = None;
        for occ in &list {
            if let Some(n) = occ.as_network_occupant()
                && n.has_any_network_flag(mask)
            {
                found = Some(n);
                break;
            }
        }
        om.release_occupant_list(&mut list);
        found
    }

    /// The occupant's network occupant picks the tool: road or one-way road uses the road tool, street the street tool, dirt road the dirt road tool, and anything else does nothing.
    /// With a tool and a movable network, each neighbor of the occupant's bounding cells' corner, checked in the order x-1, z-1, x+1, z+1, is joined when it is found on the network, is connectable, exactly one of its edges connects (street, or dirt road otherwise), and that edge faces this cell.
    /// Only the networks whose stubs connect on their own are joined ([`crate::extension::auto_connect_stub_networks`]): Road, Street, One-Way Road and Dirt Road in the original, the rule's set when a mod set one.
    pub fn connect_road_to_any_adjacent_streets(&self, occupant: &dyn OccupantInterface) {
        let networks = crate::extension::with_rules(|rules| crate::extension::auto_connect_stub_networks(rules, false));
        if networks == 0 {
            return;
        }
        let Some(net) = occupant.as_network_occupant() else { return };
        let joins = |ty: NetworkManager_eNetworkType| networks & 1u32.checked_shl(ty.0).unwrap_or(0) != 0;
        let tool = if (net.is_of_type(NET_ROAD) && joins(NET_ROAD))
            || (net.is_of_type(NET_ONE_WAY_ROAD) && joins(NET_ONE_WAY_ROAD))
        {
            self.road_tool.borrow().clone()
        } else if net.is_of_type(NET_STREET) && joins(NET_STREET) {
            self.street_tool.borrow().clone()
        } else if net.is_of_type(NET_DIRT_ROAD) && joins(NET_DIRT_ROAD) {
            self.dirt_road_tool.borrow().clone()
        } else {
            return;
        };
        let Some(tool) = tool else { return };
        if net.is_immovable() {
            return;
        }
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occupant.get_bounding_city_cells(&mut rect);
        let (x, z) = (rect.x1, rect.y1);
        let neighbors =
            [(x.wrapping_sub(1), z), (x, z.wrapping_sub(1)), (x.wrapping_add(1), z), (x, z.wrapping_add(1))];
        for (edge, &(nx, nz)) in neighbors.iter().enumerate() {
            let edge = edge.trunc::<i32>();
            let Some(n) = self.get_network(nx, nz, ADJACENT_STREET_NETWORK_MASK) else { continue };
            if !is_connectable(&*n) {
                continue;
            }
            let (mut streets, mut dirts, mut dirt_edge, mut street_edge) = (0i32, 0i32, -1i32, -1i32);
            for e in 0..4 {
                if n.connects_to_neighbor(e, NET_STREET) {
                    streets += 1;
                    street_edge = e;
                } else {
                    let c = n.connects_to_neighbor(e, NET_DIRT_ROAD);
                    dirts += i32::from(c);
                    if c {
                        dirt_edge = e;
                    }
                }
            }
            if streets + dirts == 1 && (dirt_edge == edge || street_edge == edge) {
                tool.place_network_occupants(x, z, nx, nz, 0, None, true, -1);
            }
        }
    }

    /// Runs once: marks the class initialized, resets a counter, and takes the lot developer.
    /// Then fetches each missing service (renderer, building development sim, city with its cell counts, occupant manager, terrain, traffic sim, zone manager). If any is missing, returns false.
    /// Initializes the lot map from the lots found at each cell. An empty map is sized to the city's cell counts with empty entries.
    /// Creates the maximum capacity grid (refcount 1, initialized, tract size 4, the instance id above), initializes the boundary rules, subscribes to notifications (returns false if null), and registers the debug cheats when the command center is present. Returns true.
    pub fn init_impl(&self) -> bool {
        if self.initialized() {
            return true;
        }
        STATIC_INITIALIZED.store(true, Ordering::Relaxed);
        self.put_draw_context_value(0);
        *self.lot_developer.borrow_mut() = ctx().try_lot_developer();
        if self.renderer.borrow().is_none() {
            let Some(r) = ctx().try_renderer() else { return false };
            *self.renderer.borrow_mut() = Some(r.clone());
            self.put_draw_context_value(renderer_draw_context_f14(&*r));
        }
        if self.building_development_sim.borrow().is_none() {
            let Some(b) = ctx().try_building_development_sim() else { return false };
            *self.building_development_sim.borrow_mut() = Some(b);
        }
        if self.city.borrow().is_none() {
            let Some(c) = ctx().try_city() else { return false };
            *self.city.borrow_mut() = Some(c.clone());
            self.put_city_cells_x(c.cell_count_x());
            self.put_city_cells_z(c.cell_count_z());
        }
        if self.occupant_manager.borrow().is_none() {
            let Some(o) = ctx().try_occupant_manager() else { return false };
            *self.occupant_manager.borrow_mut() = Some(o);
        }
        if self.terrain.borrow().is_none() {
            let Some(t) = ctx().try_terrain() else { return false };
            *self.terrain.borrow_mut() = Some(t);
        }
        if self.traffic_sim.borrow().is_none() {
            let Some(t) = ctx().try_traffic_sim() else { return false };
            *self.traffic_sim.borrow_mut() = Some(t);
        }
        if self.zone_manager.borrow().is_none() {
            let Some(z) = ctx().try_zone_manager() else { return false };
            *self.zone_manager.borrow_mut() = Some(z);
        }
        let filled = !self.lot_map.borrow().is_empty();
        if filled {
            let mut x = 0;
            while x < self.city_cells_x() {
                let mut z = 0;
                while z < self.city_cells_z() {
                    if let Some(lot) = LotManager::get_lot(self, x, z, true) {
                        lot.init();
                    }
                    z += 1;
                }
                x += 1;
            }
        } else {
            let mut m = self.lot_map.borrow_mut();
            m.resize_with(self.city_cells_x().wrap::<usize>(), Vec::new);
            if m.len().trunc::<i32>() > 0 {
                let cells_z = self.city_cells_z().wrap::<usize>();
                for row in m.iter_mut() {
                    row.resize(cells_z, None);
                }
            }
        }
        if self.maximum_capacity_grid.borrow().is_none() {
            let g = SimGrid::<u16>::new();
            framework::refcount::add_ref(&*g); // Adds a reference to the object being initialized.
            SimGridInterface::init(&*g);
            let g: Rc<dyn SimGridInterface<u16>> = g;
            *self.maximum_capacity_grid.borrow_mut() = Some(g.clone());
            g.set_tract_size(4);
            g.set_instance_id(MAXIMUM_CAPACITY_GRID_ID);
        }
        self.init_boundary_rules();
        if self.ms2.borrow().is_none() {
            let Some(ms2) = sl_ms2() else { return false };
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = self.as_target() {
                ZONE_DEVELOPER_NOTIFICATIONS.add(&*ms2, &t);
            }
        }
        if ctx().try_ccm().is_some() {
            let sc4 = ctx().sc4();
            if sc4.get_debug_functionality_enabled() {
                ccm_register_plop_cheats(self.as_target().as_ref());
            }
        }
        self.put_initialized(true);
        true
    }

    /// Runs once: removes the cheats, the three notifications and the message subscription; clears the boundary rules, the lot map and its rows.
    /// Shuts down and releases the tools and capacity grid; then drops the zone manager, traffic sim, terrain, terrain view, occupant manager, city, building development sim, renderer and lot developer, in that order. Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        if ctx().try_ccm().is_some() {
            ccm_unregister_plop_cheats(self.as_target().as_ref());
        }
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            if let Some(t) = self.as_target() {
                ZONE_DEVELOPER_NOTIFICATIONS.remove(&*ms2, &t);
            }
            *self.ms2.borrow_mut() = None;
        }
        self.boundary_rules_mut().clear();
        self.clear_lot_map();
        self.lot_map.borrow_mut().clear();
        for slot in [&self.dirt_road_tool, &self.street_tool, &self.road_tool] {
            let tool = slot.borrow_mut().take();
            if let Some(tool) = tool {
                tool.shutdown();
            }
        }
        let grid = self.maximum_capacity_grid.borrow_mut().take();
        if let Some(grid) = grid {
            grid.shutdown();
            framework::refcount::release(&*grid); // Release the capacity grid.
        }
        *self.zone_manager.borrow_mut() = None;
        *self.traffic_sim.borrow_mut() = None;
        *self.terrain.borrow_mut() = None;
        *self.terrain_view.borrow_mut() = None;
        *self.occupant_manager.borrow_mut() = None;
        *self.city.borrow_mut() = None;
        *self.building_development_sim.borrow_mut() = None;
        *self.renderer.borrow_mut() = None;
        let ld = self.lot_developer.borrow_mut().take();
        drop(ld);
        true
    }
}

impl LotRemnantsHost for ZoneDeveloper {
    fn city_cell_counts(&self) -> (i32, i32) {
        (self.city_cells_x(), self.city_cells_z())
    }
    fn current_zone_type(&self) -> i32 {
        self.zone_type()
    }
    fn exists_network_of_type_virtual(&self, x: i32, z: i32, mask: u32) -> bool {
        ZoneDeveloperInterface::exists_network_of_type(self, x, z, mask)
    }
    fn create_lot_if_possible_virtual(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        LotManager::create_lot_if_possible(self, x, z, w, h, facing, lot, false, false, None)
    }
    fn can_create_lot_on_cell_direct(&self, x: i32, z: i32, ignore_zone: bool, ignore_water: bool) -> i32 {
        self.can_create_lot_on_cell(x, z, ignore_zone, ignore_water)
    }
}

impl Drop for ZoneDeveloper {
    /// The maps, lists and lot map are dropped with the struct, and the `Rc` field releases its reference.
    fn drop(&mut self) {}
}

impl Object for ZoneDeveloper {
    // Interface ids 0x681905bd, 0x452294aa and 0xe4fda3d4 return a matching secondary interface pointer. Ids 1 and 0xe818ed2b return `this`. Each adds a reference and returns true; other ids return false.
    // AddRef increments the count. Release decrements it and returns the new count while it is at least 2. On the last reference it shuts down and returns 0; the owner's `Rc` frees the object.
    framework::interfaces! { ZoneDeveloper [ref_count signed => ZoneDeveloperInterface::shutdown] {
        dyn Object,
        dyn MessageTarget2Interface,
        dyn LotManager,
        dyn Serializable,
        dyn ZoneDeveloperInterface,
    } }
}

impl ZoneDeveloperInterface for ZoneDeveloper {
    fn as_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        self.me.upgrade().map(|m| m as Rc<dyn LotManager>)
    }
    /// Calls [`ZoneDeveloper::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }
    /// Calls [`ZoneDeveloper::shutdown_impl`].
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn highlight_parcels(
        &self,
        cell_region: &CellRegion<i32>,
        zone_type: ZoneManager_ZoneType,
        point: Option<&GridPoint<i32>>,
        out_cell_region: Option<&mut Option<CellRegion<i32>>>,
    ) {
        self.highlight_parcels_impl(cell_region, zone_type, point, out_cell_region);
    }
    fn do_parcellization(&self, cell_region: &CellRegion<i32>, zone_type: ZoneManager_ZoneType, privileged: bool) {
        self.do_parcellization_impl(cell_region, zone_type, privileged);
    }
    /// Stores the three flags into the developer's option fields, in the order the arguments are given.
    fn set_options(&self, enable_swap_layout: bool, enable_lay_streets: bool, enable_single_lot: bool) {
        self.put_swap_layout(u8::from(enable_swap_layout));
        self.put_lay_streets(u8::from(enable_lay_streets));
        self.put_single_lot_mode(u8::from(enable_single_lot));
    }
    fn exists_network_of_type(&self, x: i32, z: i32, mask: u32) -> bool {
        self.exists_network_of_type_impl(x, z, mask)
    }
    fn is_cell_water(&self, x: i32, z: i32) -> bool {
        // Reports whether a cell has water by asking the terrain map with the same coordinates.
        self.terrain
            .borrow()
            .as_ref()
            .expect("this+0x58 spTerrain")
            .cell_has_water(x.cast_unsigned(), z.cast_unsigned())
    }
}

impl LotManager for ZoneDeveloper {
    /// Forwards Init to [`ZoneDeveloper::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }
    /// Forwards Shutdown to [`ZoneDeveloper::shutdown_impl`].
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Looks up the lot at a cell by delegating to [`ZoneDeveloper::get_lot_impl`].
    fn get_lot(&self, x: i32, z: i32, include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.get_lot_impl(x, z, include_hidden)
    }
    /// Looks up the lot at a world position by delegating to [`ZoneDeveloper::get_lot_by_position_impl`].
    fn get_lot_by_position(&self, world_pos: &Vector3) -> Option<Rc<dyn LotInterface>> {
        self.get_lot_by_position_impl(world_pos)
    }
    /// Collects lots within a cell rectangle by delegating to [`ZoneDeveloper::get_lots_in_cell_rect_impl`]. The count that implementation returns is discarded by this trait signature.
    fn get_lots_in_cell_rect(
        &self,
        out_lots: &mut Vec<Rc<dyn LotInterface>>,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        include_hidden: bool,
    ) {
        self.get_lots_in_cell_rect_impl(out_lots, x1, z1, x2, z2, include_hidden);
    }
    /// Collects lots surrounding a given lot by delegating to [`ZoneDeveloper::get_lots_surrounding_lot_impl`].
    fn get_lots_surrounding_lot(
        &self,
        target_lot: Option<&Rc<dyn LotInterface>>,
        out_lots: &mut Vec<Rc<dyn LotInterface>>,
        direction: i32,
    ) {
        self.get_lots_surrounding_lot_impl(
            &**target_lot.expect("GetLotsSurroundingLot(null): the original crashes"),
            out_lots,
            direction,
        );
    }
    /// Collects lots surrounding a cell by delegating to [`ZoneDeveloper::get_lots_surrounding_lot_at_cell_impl`], whose result is the count.
    fn get_lots_surrounding_lot_at_cell(
        &self,
        x: i32,
        z: i32,
        out_lots: &mut Vec<Rc<dyn LotInterface>>,
        distance: i32,
    ) -> bool {
        self.get_lots_surrounding_lot_at_cell_impl(x, z, out_lots, distance) != 0
    }
    /// Collects lots surrounding a rectangle by delegating to [`ZoneDeveloper::get_lots_surrounding_rect_impl`].
    fn get_lots_surrounding_rect(&self, rect: &GridRect<i32>, out_lots: &mut Vec<Rc<dyn LotInterface>>, side: i32) {
        self.get_lots_surrounding_rect_impl(rect, out_lots, side);
    }
    /// Finds the vertices at a lot's edge by delegating to [`get_vertices_at_edge_of_lot_in`].
    fn get_vertices_at_edge_of_lot(&self, rect: &GridRect<i32>, bit: i32, out_rect: &mut GridRect<i32>) {
        get_vertices_at_edge_of_lot_in(rect, bit, out_rect);
    }
    /// Finds the neighbouring cells at a lot's edge by delegating to [`get_neighbor_cells_at_edge_of_lot_in`], with two associated fields supplied as well.
    fn get_neighbor_cells_at_edge_of_lot(&self, rect: &GridRect<i32>, bit: i32, out_rect: &mut GridRect<i32>) -> bool {
        get_neighbor_cells_at_edge_of_lot_in(self.city_cells_x(), self.city_cells_z(), rect, bit, out_rect)
    }
    fn get_random_lot(&self) -> Option<Rc<dyn LotInterface>> {
        self.get_random_lot_impl()
    }
    fn get_occupant_lot(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        self.get_occupant_lot_impl(&**occupant.expect("GetOccupantLot(null): the original crashes"))
    }
    /// Returns an iterator over the safe lot list. The iterator stays registered with that list until it is released.
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        self.lots.get_iterator()
    }
    /// Returns the number of lots, read from the safe lot list's count.
    fn get_lot_count(&self) -> i32 {
        self.lots.count.get()
    }
    /// Delegates to [`ZoneDeveloper::get_lot_savvy_terrain_vertex_altitude_impl`].
    fn get_lot_savvy_terrain_vertex_altitude(
        &self,
        x: i32,
        z: i32,
        lot: Option<&Rc<dyn LotInterface>>,
        out_on_lot: Option<&mut bool>,
    ) -> f32 {
        self.get_lot_savvy_terrain_vertex_altitude_impl(x, z, lot, out_on_lot)
    }
    /// Delegates to [`ZoneDeveloper::get_lot_savvy_terrain_altitude_impl`].
    fn get_lot_savvy_terrain_altitude(&self, x: f32, z: f32, out_on_lot: Option<&mut bool>) -> f32 {
        self.get_lot_savvy_terrain_altitude_impl(x, z, out_on_lot)
    }
    /// Delegates to [`ZoneDeveloper::get_lot_savvy_cell_altitude_impl`].
    fn get_lot_savvy_cell_altitude(&self, x: i32, z: i32, out_on_lot: Option<&mut bool>) -> f32 {
        self.get_lot_savvy_cell_altitude_impl(x, z, out_on_lot)
    }
    /// Delegates to [`ZoneDeveloper::can_create_lot_impl`].
    fn can_create_lot(
        &self,
        x: i32,
        z: i32,
        width: i32,
        height: i32,
        ignore_water: bool,
        allow_hidden: bool,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        self.can_create_lot_impl(x, z, width, height, ignore_water, allow_hidden, lot_configuration)
    }
    /// Delegates to [`ZoneDeveloper::can_create_plopped_lot_impl`].
    fn can_create_plopped_lot(
        &self,
        rect: GridRect<i32>,
        facing: i32,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        self.can_create_plopped_lot_impl(rect, facing, lot_configuration)
    }
    /// Delegates to [`ZoneDeveloper::create_lot_if_possible_impl`].
    fn create_lot_if_possible(
        &self,
        x: i32,
        z: i32,
        width: i32,
        height: i32,
        facing: i32,
        out_lot: &mut Option<Rc<dyn LotInterface>>,
        ignore_water: bool,
        allow_hidden: bool,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        self.create_lot_if_possible_impl(
            x,
            z,
            width,
            height,
            facing,
            out_lot,
            ignore_water,
            allow_hidden,
            lot_configuration,
        )
    }
    /// Delegates to [`ZoneDeveloper::create_lot_impl`].
    fn create_lot(
        &self,
        x: i32,
        z: i32,
        width: i32,
        height: i32,
        facing: i32,
        out_lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        self.create_lot_impl(x, z, width, height, facing, out_lot)
    }
    fn delete_lot(&self, lot: Option<&Rc<dyn LotInterface>>) {
        self.delete_lot_impl(lot.expect("DeleteLot(null): the original crashes"));
    }
    fn delete_lots(&self, min_x: i32, min_z: i32, max_x: i32, max_z: i32) {
        self.delete_lots_impl(min_x, min_z, max_x, max_z);
    }
    fn get_lot_vertex_altitude_adjustment_range(&self, x: i32, z: i32, out_lo: &mut f32, out_hi: &mut f32) {
        (*out_lo, *out_hi) = self.get_lot_vertex_altitude_adjustment_range_impl(x, z);
    }
    /// Returns the maximum-capacity grid handle stored on the developer.
    fn get_maximum_capacity_grid(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        self.maximum_capacity_grid.borrow().clone()
    }
}

impl MessageTarget2Interface for ZoneDeveloper {
    /// Handles a message; see [`ZoneDeveloper::do_message_impl`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Serializable for ZoneDeveloper {
    /// Writes the developer's state to the stream by delegating to [`ZoneDeveloper::write_impl`].
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    /// Reads the developer's state from the stream by delegating to [`ZoneDeveloper::read_impl`].
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        /// Class identifier used for zone developers.
        return CLSID_ZONE_DEVELOPER
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-04b: DoMessage and what it reaches (street connections across rail, the plop cheats), the
// highlight, the deferred operations, DrawStreet/SimpleParcellize, the boundary examination and
// the parcellizable region.

/// The rail network type (`ConnectStreetsAcrossRail`'s ConnectsToNeighbor(edge, 1)).
const NET_RAIL: NetworkManager_eNetworkType = NetworkManager_eNetworkType(1);
/// Message ID for draw-context changes, handled by `do_message`.
pub const MSG_DRAW_CONTEXT_CHANGED: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_CITY_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// Message ID for deferring occupant operations.
pub const MSG_DEFER_OCCUPANT_OPERATIONS: u32 = <msg::DeferOccupantOperations as MessageId>::ID;

/// The network flags that make `DoMessage` ignore an inserted network occupant (0x80200090).
const IGNORED_NETWORK_FLAGS: u32 = 0x8020_0090;
/// `PlaceNetworkOccupants`' network mask in `DrawStreet` (3145).
const DRAW_STREET_MASK: u32 = 0xc49;
/// `ExamineCell`'s occupant types that block a boundary.
const EXAMINE_BLOCKING_TYPES: [u32; 2] = [0x2781_28a0, 0x2890_d4de];

/// Delay helper taking milliseconds and a flag. Implemented in av_lib.
fn game_delay(ms: u32, b: bool) {
    ::av_lib::utility::game_delay(ms, b);
}

/// The occupant carried by a message (`GetVoid1`), as in `lot_developer.rs`.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// The inline cell test on `region`: `x - x1 < f18 && z - y1 < f1c && bit` (unsigned compares).
fn region_bit(r: &CellRegion<i32>, x: i32, z: i32) -> bool {
    r.is_cell_set(x.wrapping_sub(r.bounds.x1).cast_unsigned(), z.wrapping_sub(r.bounds.y1).cast_unsigned())
}

/// The raw bit `rows[i][j >> 5] >> j & 1` (no bounds test, as the original).
fn row_bit(r: &CellRegion<i32>, i: u32, j: u32) -> bool {
    (r.rows[i as usize][(j >> 5) as usize].wrapping_shr(j) & 1) != 0
}

/// Draws a street from start to end within the region. A lone cell is placed if it lies inside the region. Otherwise it steps toward the end, skipping outside cells. Each run of inside cells is placed whole, or cell by cell when `singles` is set and the run is one cell. A failed run retries with its start, its end, or both trimmed by one. With `singles`, every cell of a run is also placed alone. Reaching the end through a gap places the end cell with the same retries. Arithmetic wraps at 32 bits.
pub fn draw_street_in(
    r: &CellRegion<i32>,
    x1: i32,
    z1: i32,
    x2: i32,
    z2: i32,
    singles: bool,
    place: &mut dyn FnMut(i32, i32, i32, i32) -> bool,
) {
    let (mut a2, mut a3) = (x1, z1);
    let dx = x2.wrapping_sub(a2);
    if dx == 0 && z2 == a3 {
        if region_bit(r, x2, z2) {
            place(x2, z2, x2, z2);
        }
        return;
    }
    let dz = z2.wrapping_sub(a3);
    let sz = if z2 > a3 {
        1
    } else if dz <= -2 {
        -1
    } else {
        dz
    };
    let sx = if x2 > a2 {
        1
    } else if dx > -2 {
        dx
    } else {
        -1
    };
    let (bx, bz) = (x2.wrapping_sub(sx), z2.wrapping_sub(sz));
    loop {
        if !region_bit(r, a2, a3) && (a3 != z2 || a2 != x2) {
            a3 = a3.wrapping_add(sz);
            a2 = a2.wrapping_add(sx);
            loop {
                if region_bit(r, a2, a3) {
                    break;
                }
                if z2 == a3 && x2 == a2 {
                    break;
                }
                a2 = a2.wrapping_add(sx);
                a3 = a3.wrapping_add(sz);
            }
        }
        if a3 == z2 && a2 == x2 {
            break;
        }
        let (mut e2, mut e3) = (a2, a3);
        loop {
            if x2 == e2 && z2 == e3 {
                break;
            }
            if !region_bit(r, e2.wrapping_add(sx), e3.wrapping_add(sz)) {
                break;
            }
            e2 = e2.wrapping_add(sx);
            e3 = e3.wrapping_add(sz);
        }
        if (a2 != e2 || !singles || a3 != e3) && !place(a2, a3, e2, e3) {
            let (n2, n3) = (a2.wrapping_add(sx), a3.wrapping_add(sz));
            if !place(n2, n3, x2, z2) && !place(a2, a3, bx, bz) {
                place(n2, n3, bx, bz);
            }
        }
        if singles {
            if a2 != e2 || a3 != e3 {
                let (lz, lx) = (e3.wrapping_sub(sz), e2.wrapping_sub(sx));
                loop {
                    place(a2, a3, a2, a3);
                    if lx != a2 {
                        a2 = a2.wrapping_add(sx);
                        a3 = a3.wrapping_add(sz);
                        continue;
                    }
                    if lz == a3 {
                        break;
                    }
                    a2 = a2.wrapping_add(sx);
                    a3 = a3.wrapping_add(sz);
                }
            }
            place(e2, e3, e2, e3);
        }
        a2 = e2;
        a3 = e3;
        if a2 == x2 && a3 == z2 {
            return;
        }
        a2 = a2.wrapping_add(sx);
        a3 = a3.wrapping_add(sz);
    }
    let nx = sx.wrapping_add(x2);
    if !region_bit(r, x2, z2) || place(x2, z2, x2, z2) {
        return;
    }
    let nz = sz.wrapping_add(z2);
    if place(nx, nz, x2, z2) || place(x2, z2, bx, bz) {
        return;
    }
    place(nx, nz, bx, bz);
}

/// Fills the bounds of the region with a grid of lots. A stored setting from 0 to 3 chooses the start column and row and the step directions, and a second setting of 3 or 0 swaps the axes. With the street flag set, a street is drawn every spacing+1 columns, then every rows, leaving 2 cells on each side. A lot facing the road is then created on every cell, columns then rows. Values outside 0..3 are treated as 0.
pub fn simple_parcellize_in(
    b: GridRect<i32>,
    f168: i32,
    f16c: i32,
    f12e: bool,
    spacing: i32,
    draw: &mut dyn FnMut(i32, i32, i32, i32),
    face: &mut dyn FnMut(i32, i32),
) {
    let (x0, z0, x_up, z_up) = match f168 {
        0 => {
            let e = f16c == 3;
            (if e { b.x1 } else { b.x2 }, b.y1, e, true)
        }
        1 => (b.x2, if f16c == 0 { b.y1 } else { b.y2 }, false, f16c == 0),
        2 => {
            let e = f16c == 3;
            (if e { b.x1 } else { b.x2 }, b.y2, e, false)
        }
        3 => (b.x1, if f16c == 0 { b.y1 } else { b.y2 }, true, f16c == 0),
        _ => (0, 0, false, false),
    };
    if f12e {
        let (mut x, mut neg, mut n) = (x0, x0.wrapping_neg(), 0i32);
        while x >= b.x1 {
            let step = if x_up { 1 } else { -1 };
            if b.x2 < x {
                break;
            }
            if n >= spacing && x.wrapping_sub(b.x1) >= 2 && b.x2.wrapping_add(neg) >= 2 {
                draw(x, b.y1, x, b.y2);
                n = 0;
            } else {
                n = n.wrapping_add(1);
            }
            x = x.wrapping_add(step);
            neg = neg.wrapping_sub(step);
        }
        let (mut z, mut neg, mut n) = (z0, z0.wrapping_neg(), 0i32);
        while z >= b.y1 {
            let step = if z_up { 1 } else { -1 };
            if b.y2 < z {
                break;
            }
            if n >= spacing && z.wrapping_sub(b.y1) >= 2 && b.y2.wrapping_add(neg) >= 2 {
                draw(b.x1, z, b.x2, z);
                n = 0;
            } else {
                n = n.wrapping_add(1);
            }
            z = z.wrapping_add(step);
            neg = neg.wrapping_sub(step);
        }
    }
    if b.x1 <= b.x2 {
        for x in b.x1..=b.x2 {
            if b.y1 <= b.y2 {
                for z in b.y1..=b.y2 {
                    face(x, z);
                }
            }
        }
    }
}

/// Shrinks the region to the bounding box of its set cells, relative to the region. An empty region gives 0,0,0,0. The box is copied in only when it is smaller than the region, and it replaces the region's contents in place.
pub fn compress_region(region: &mut CellRegion<i32>) {
    let (w, h) = (region.width.cast_signed(), region.height.cast_signed());
    let mut empty = true;
    let (mut max_x, mut max_z, mut min_x, mut min_z) = (i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    let mut x = 0;
    while x < w {
        if h > 0 {
            let mut z = 0i32;
            loop {
                if row_bit(region, x.cast_unsigned(), z.cast_unsigned()) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_z = min_z.min(z);
                    max_z = max_z.max(z);
                    empty = false;
                }
                z += 1;
                if z == h {
                    break;
                }
            }
        }
        x += 1;
    }
    let (hi_z, lo_z, hi_x, lo_x) = if empty { (0, 0, 0, 0) } else { (max_z, min_z, max_x, min_x) };
    if hi_z >= h.wrapping_sub(1) && hi_x >= w.wrapping_sub(1) && lo_z <= 0 && lo_x <= 0 {
        return;
    }
    let (x1, y1) = (region.bounds.x1, region.bounds.y1);
    let n = GridRect {
        x1: lo_x.wrapping_add(x1),
        y1: lo_z.wrapping_add(y1),
        x2: x1.wrapping_add(hi_x),
        y2: y1.wrapping_add(hi_z),
    };
    let mut cm = framework::landfill_zone::BoolCellMap::new(
        n.x2.wrapping_add(1).wrapping_sub(n.x1).cast_unsigned(),
        n.y2.wrapping_add(1).wrapping_sub(n.y1).cast_unsigned(),
        true,
    );
    let mut out = CellRegion::<i32> {
        bounds: n,
        unused_10: 0,
        width: cm.size_x,
        height: cm.size_z,
        row_word_count: cm.words,
        rows: std::mem::take(&mut cm.cells),
    };
    let (ow, oh) = (out.width.cast_signed(), out.height.cast_signed());
    let (dx, dz) = (n.x1.wrapping_sub(x1).cast_unsigned(), n.y1.wrapping_sub(y1).cast_unsigned());
    for i in 0..ow.max(0) {
        for j in 0..oh.max(0) {
            let set = row_bit(region, (i.cast_unsigned()).wrapping_add(dx), dz.wrapping_add(j.cast_unsigned()));
            let bit = 1u32.wrapping_shl(j.cast_unsigned());
            let word = &mut out.rows[i.wrap::<usize>()][(j.cast_unsigned() >> 5) as usize];
            if set {
                *word |= bit;
            } else {
                *word &= !bit;
            }
        }
    }
    *region = out;
}

impl ZoneDeveloper {
    /// Connects streets across rail lines beside a network occupant. This applies only when the occupant is a movable dirt road or street. For each of the four neighbours of the bounding cells' corner, if a rail runs across it, checked by its connections to that neighbour in an alternating pattern that stops at the first mismatch, the cell beyond is joined. It is joined with the street tool if it holds a street, otherwise with the dirt road tool.
    pub fn connect_streets_across_rail(&self, occupant: &dyn OccupantInterface) {
        let Some(net) = occupant.as_network_occupant() else { return };
        let (Some(dirt), Some(street)) = (self.dirt_road_tool.borrow().clone(), self.street_tool.borrow().clone())
        else {
            return;
        };
        if net.is_immovable() {
            return;
        }
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occupant.get_bounding_city_cells(&mut rect);
        let (x, z) = (rect.x1, rect.y1);
        const ALONG_Z: [bool; 4] = [false, true, false, true];
        const ALONG_X: [bool; 4] = [true, false, true, false];
        let dirs = [
            ((x.wrapping_sub(1), z), ALONG_Z, (x.wrapping_sub(2), z)),
            ((x, z.wrapping_sub(1)), ALONG_X, (x, z.wrapping_sub(2))),
            ((x.wrapping_add(1), z), ALONG_Z, (x.wrapping_add(2), z)),
            ((x, z.wrapping_add(1)), ALONG_X, (x, z.wrapping_add(2))),
        ];
        for ((nx, nz), pattern, (tx, tz)) in dirs {
            let Some(rail) = self.get_network(nx, nz, 2) else { continue };
            if rail.get_network_flag() & 0x1f4f != 2 {
                continue;
            }
            if !(0..4).all(|e| rail.connects_to_neighbor(e, NET_RAIL) == pattern[e.wrap::<usize>()]) {
                continue;
            }
            if self.get_network(tx, tz, 8).is_some_and(|s| s.is_of_type(NET_STREET)) {
                street.place_network_occupants(x, z, tx, tz, 0, None, true, -1);
            } else if self.get_network(tx, tz, 0x800).is_some_and(|d| d.is_of_type(NET_DIRT_ROAD)) {
                dirt.place_network_occupants(x, z, tx, tz, 0, None, true, -1);
            }
        }
    }

    /// The lot developer behind `building_development_sim` (`GetLotDeveloper`).
    fn plop_lot_developer(&self) -> Rc<dyn LotDeveloperInterface> {
        let bds = self.building_development_sim.borrow().clone().expect("this+0x38 null (the original crashes)");
        bds.get_lot_developer().expect("GetLotDeveloper null (the original crashes)")
    }

    /// Plops one lot of every configured type onto the city grid, scanning cells in order (x, then z) from the origin. Each configuration goes to the next cell where lot creation succeeds, and a default lot is built there. The cursor then skips width + 1 cells. Stops when the cells run out. Pauses 1000 ms every 16 lots.
    pub fn plop_all_lot_types(&self) {
        let lcm = ctx().lot_configuration_manager();
        let map = lcm.get_lot_configuration_map();
        let max_x = self.city_cells_x().wrapping_sub(1).max(0);
        let max_z = self.city_cells_z().wrapping_sub(1).max(0);
        let (mut state, mut x, mut z, mut count) = (0u8, 0i32, 0i32, 0i32);
        for (_, cfg) in map.iter() {
            let (mut w, mut h) = (0u32, 0u32);
            cfg.get_size(&mut w, &mut h);
            let mut step = state != 0;
            if state == 0 {
                state = 1;
            }
            let mut lot: Option<Rc<dyn LotInterface>>;
            loop {
                if step {
                    if state == 2 {
                        return;
                    }
                    x = x.wrapping_add(1);
                    if x > max_x {
                        z = z.wrapping_add(1);
                        x = 0;
                        if z > max_z {
                            return;
                        }
                    }
                }
                step = true;
                lot = None;
                if LotManager::create_lot_if_possible(
                    self,
                    x,
                    z,
                    w.cast_signed(),
                    h.cast_signed(),
                    0,
                    &mut lot,
                    true,
                    false,
                    Some(cfg),
                ) {
                    break;
                }
            }
            self.plop_lot_developer().construct_default_lot(lot.as_ref(), Some(cfg), 0, false);
            drop(lot);
            if w != u32::MAX {
                for _ in 0..=u64::from(w) {
                    if state == 0 {
                        state = 1;
                    } else if state != 2 {
                        x = x.wrapping_add(1);
                        if x > max_x {
                            z = z.wrapping_add(1);
                            x = 0;
                            if z > max_z {
                                state = 2;
                            }
                        }
                    }
                }
            }
            count = count.wrapping_add(1);
            if count.trailing_zeros() >= 4 {
                game_delay(1000, true);
            }
        }
    }

    /// Places one lot for every building type, spiralling outward from the city centre. Each building type gets a generic lot configuration at the first spiral cell where lot creation succeeds. The spiral then skips width + 1 cells. Stops when the spiral is exhausted. Pauses 100 ms every 16 lots.
    pub fn plop_all_building_types(&self) {
        let lcm = ctx().lot_configuration_manager();
        let (cx, cz) = (self.city_cells_x(), self.city_cells_z());
        let mut it = ::av_automata::watercraft::SpiralIterator::default();
        it.max_x = if cx <= 0 { 0 } else { cx.wrapping_sub(1) };
        it.max_z = if cz <= 0 { 0 } else { cz.wrapping_sub(1) };
        it.cur_x = cx / 2;
        it.cur_z = cz / 2;
        it.leg_end_x = it.cur_x.wrapping_add(1);
        it.leg_end_z = it.cur_z;
        it.mode = 1;
        it.leg_len = 1;
        it.state = 0;
        it.axis = 1;
        it.blocked_mask = 0;
        it.ring_counter = 0;
        if cx < -1 || cz < -1 || it.max_x < it.cur_x || it.max_z < it.cur_z {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let mut types = Vec::new();
        ctx().building_development_sim().get_all_building_types_vec(&mut types);
        let (mut x, mut z, mut count) = (0i32, 0i32, 0i32);
        for &ty in &types {
            let mut cfg = None;
            lcm.create_generic_lot_configuration(&mut cfg, ty);
            let (mut w, mut h) = (0u32, 0u32);
            cfg.as_ref().expect("CreateGenericLotConfiguration null (the original crashes)").get_size(&mut w, &mut h);
            let mut spent = true;
            while it.get_next(&mut x, &mut z) {
                let mut lot = None;
                if LotManager::create_lot_if_possible(
                    self,
                    x,
                    z,
                    w.cast_signed(),
                    h.cast_signed(),
                    0,
                    &mut lot,
                    true,
                    false,
                    cfg.as_ref(),
                ) {
                    self.plop_lot_developer().construct_default_lot(lot.as_ref(), cfg.as_ref(), ty, false);
                    drop(lot);
                    if w != u32::MAX {
                        for _ in 0..=u64::from(w) {
                            it.get_next(&mut x, &mut z);
                        }
                    }
                    count = count.wrapping_add(1);
                    if count.trailing_zeros() >= 4 {
                        game_delay(100, true);
                    }
                    spent = false;
                    break;
                }
            }
            if spent {
                break;
            }
        }
    }

    /// Handles developer messages and always returns true.
    /// - `0xa6b79602`: stores the integer payload in an internal field.
    /// - `0x26d31ec1`: fetches the terrain view and the street, dirt road and road tools from the network manager when they are missing. If the second flag is set, runs post-city-init on each lot at its own location.
    /// - `0x99ef1142` with data `0xc772bf98`: unless the network occupant has flag `0x80200090`, deletes the lot on the occupant's cell. For an RCI zone, it is replaced by remnants using the same rectangle and facing, with the zone type set to its zone type. Data value 1 or 2 then connects the road to any adjacent streets, and 3 connects streets across rail.
    /// - `0x230e27ac`: runs the cheat that plops all lot types or all building types, chosen by data 1.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::ViewChanged(_) => {
                self.put_draw_context_value(draw_context_value_of(msg));
            }
            msg::CityPostInit(_) => {
                if self.terrain_view.borrow().is_none() {
                    let tv =
                        ::av_lib::sl_accessor::terrain_view().expect("SL::TerrainView() null (the original crashes)");
                    *self.terrain_view.borrow_mut() = Some(tv);
                }
                for (slot, ty) in [
                    (&self.street_tool, NET_STREET),
                    (&self.dirt_road_tool, NET_DIRT_ROAD),
                    (&self.road_tool, NET_ROAD),
                ] {
                    if slot.borrow().is_none() {
                        let nm = ::av_lib::sl_accessor::network_manager()
                            .expect("SL::NetworkManager() null (the original crashes)");
                        let tool = nm.get_network_tool(ty, true).expect("GetNetworkTool null (the original crashes)");
                        *slot.borrow_mut() = Some(tool.clone());
                        tool.init();
                    }
                }
                if self.loaded_from_save() == 0 {
                    return true;
                }
                let mut x = 0;
                while x < self.city_cells_x() {
                    let mut z = 0;
                    while z < self.city_cells_z() {
                        let lot = self.lot_map.borrow()[x.wrap::<usize>()][z.wrap::<usize>()].clone();
                        if let Some(lot) = lot {
                            let (mut lx, mut lz) = (0, 0);
                            lot.get_location(&mut lx, &mut lz);
                            if x == lx && z == lz {
                                lot.post_city_init();
                            }
                        }
                        z += 1;
                    }
                    x += 1;
                }
            }
            msg::OccupantInserted(_) => {
                if <msg::OccupantInserted as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().occupant_type
                    != NETWORK_OCCUPANT_TYPE
                {
                    return true;
                }
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original crashes)");
                if let Some(n) = occ.as_network_occupant()
                    && n.has_any_network_flag(IGNORED_NETWORK_FLAGS)
                {
                    return true;
                }
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let city = self.city.borrow().clone().expect("this+0x40 null (the original crashes)");
                let (mut x, mut z) = (0, 0);
                city.position_to_cell(pos[0], pos[2], &mut x, &mut z);
                // The original indexes the lot map unchecked.
                let lot = self.lot_map.borrow()[x.wrap::<usize>()][z.wrap::<usize>()].clone();
                if let Some(lot) = lot {
                    let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                    lot.get_bounding_rect(&mut r);
                    let facing = lot.get_facing();
                    self.put_zone_type(lot.get_zone_type());
                    LotManager::delete_lot(self, Some(&lot));
                    let zm = self.zone_manager.borrow().clone().expect("this+0x70 null (the original crashes)");
                    if zm.is_rci_zone(self.zone_type()) {
                        self.create_lot_remnants(
                            r.x1,
                            r.y1,
                            1i32.wrapping_sub(r.x1).wrapping_add(r.x2),
                            1i32.wrapping_sub(r.y1).wrapping_add(r.y2),
                            facing,
                        );
                    }
                    self.put_zone_type(0);
                }
                let d4 = msg.get_data(4);
                if d4.wrapping_sub(1) < 2 {
                    self.connect_road_to_any_adjacent_streets(&*occ);
                } else if d4 == 3 {
                    self.connect_streets_across_rail(&*occ);
                }
            }
            msg::Cheat(_) => {
                if msg.get_data(1) == u64::from(CHEAT_PLOP_ALL_LOTS) {
                    self.plop_all_lot_types();
                } else if msg.get_data(1) == u64::from(CHEAT_PLOP_ALL_BUILDINGS) {
                    self.plop_all_building_types();
                }
            }
            _ => {}
        });
        true
    }

    /// Clears highlight state: empties the two highlight lists, resets the street and road tools, and clears the terrain view's current selections. Each is done only if present.
    pub fn clear_highlight(&self) {
        self.cells_178_mut().clear();
        self.cells_190_mut().clear();
        let street = self.street_tool.borrow().clone();
        if let Some(t) = street {
            t.reset();
        }
        let road = self.road_tool.borrow().clone();
        if let Some(t) = road {
            t.reset();
        }
        let tv = self.terrain_view.borrow().clone();
        if let Some(tv) = tv {
            tv.clear_current_selections();
        }
    }

    /// Posts a message carrying the defer flag to the developer's target.
    pub fn defer_occupant_operations(&self, defer: bool) {
        let m = framework::message2::StandardMessage::with_type(MSG_DEFER_OCCUPANT_OPERATIONS);
        framework::message2::Message2::set_data(&*m, 1, u64::from(defer));
        let ms2 = self.ms2.borrow().clone().expect("this+0x28 null (the original crashes)");
        let m: MessageRef = m;
        ms2.message_post(&m, false);
    }

    /// Draws a street by delegating to [`draw_street_in`]. The street tool places with mask `0xc49`, using itself as the second tool, with an extra -1 argument.
    pub fn draw_street(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool) {
        let r = self.zone_region().clone().expect("this+0x138 null (the original crashes)");
        draw_street_in(&r, x1, z1, x2, z2, singles, &mut |a, b, c, d| {
            let t = self.street_tool.borrow().clone().expect("this+0x80 null (the original crashes)");
            t.place_network_occupants(a, b, c, d, DRAW_STREET_MASK, Some(&t), self.not_highlighting() != 0, -1)
                .trunc::<u8>()
                != 0
        });
    }

    /// Parcellizes the region with the given spacing; see [`simple_parcellize_in`]. Draws streets without singles and creates a face-road lot on each cell. Then deletes and clears the region.
    pub fn simple_parcellize(&self, spacing: i32) {
        let b = self.zone_region().as_ref().expect("this+0x138 null (the original crashes)").bounds;
        simple_parcellize_in(
            b,
            self.outer_side(),
            self.inner_side(),
            self.lay_streets() != 0,
            spacing,
            &mut |x1, z1, x2, z2| self.draw_street(x1, z1, x2, z2, false),
            &mut |x, z| {
                let mut facings = Vec::new();
                let mut lot = None;
                self.create_lot_to_face_road(x, z, 1, 1, &mut facings, &mut lot);
            },
        );
        *self.zone_region_mut() = None;
    }

    /// Evaluates one cell's boundary condition and cost. With no network matching mask `0x1f4f`, a lot or water blocks the cell (condition 2, cost +5), as does any occupant of type `0x278128a0` or `0x2890d4de`. Otherwise masks `0x104` and then 2 block the cell. Masks `0x808`, `0x401` and `0x40` cost 30, 100 and 400 and set a zero condition to 1. A condition still 0 costs 1.
    pub fn examine_cell(&self, x: i32, z: i32, bc: &mut i32, cost: &mut i32) {
        let exists = |mask: u32| ZoneDeveloperInterface::exists_network_of_type(self, x, z, mask);
        let block = |bc: &mut i32, cost: &mut i32| {
            *bc = 2;
            *cost = cost.wrapping_add(5);
        };
        if !exists(LOT_CELL_NETWORK_MASK) {
            if LotManager::get_lot(self, x, z, false).is_none() && !ZoneDeveloperInterface::is_cell_water(self, x, z) {
                let om = self.occupant_manager.borrow().clone().expect("this+0x50 null (the original crashes)");
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                let cell = [x, z];
                om.get_occupants_by_standard_city_cells(&mut list, Some(&cell), Some(&cell), 0, 0xffff_ffff);
                for occ in &list {
                    if EXAMINE_BLOCKING_TYPES.contains(&occ.get_type()) {
                        block(bc, cost);
                    }
                }
                om.release_occupant_list(&mut list);
            } else {
                block(bc, cost);
            }
        } else if exists(0x104) {
            block(bc, cost);
        } else {
            let add = if exists(0x808) {
                Some(30)
            } else if exists(0x401) {
                Some(100)
            } else if exists(0x40) {
                Some(400)
            } else {
                if exists(2) {
                    block(bc, cost);
                }
                None
            };
            if let Some(add) = add {
                if *bc <= 0 {
                    *bc = 1;
                }
                *cost = cost.wrapping_add(add);
            }
        }
        if *bc == 0 {
            *cost = cost.wrapping_add(1);
        }
    }

    /// Examines the boundaries by delegating to [`Self::examine_boundaries_with`].
    pub fn examine_boundaries(&self) {
        self.examine_boundaries_with(&mut |x, z, bc, cost| self.examine_cell(x, z, bc, cost));
    }

    /// Examines the cells just outside each edge of the region's first and last rows and columns (clamped to the city), recording a cost for each side: 0 for z - 1, 2 for z + 1, 3 for x - 1, 1 for x + 1. Costs start at zero, and examination only runs when the swap flag is clear.
    /// The costliest side (first on ties) and the cheaper perpendicular side pick the layout, and the layout flag is set to 1. When the flag is set, the zone type is 1 or 2, and both extents are at least 2, the extents are swapped and the layout flag becomes 0. A second flag swaps them back and sets the layout flag to its own value.
    pub fn examine_boundaries_with(&self, examine: &mut dyn FnMut(i32, i32, &mut i32, &mut i32)) {
        let r = self.zone_region().clone().expect("this+0x138 null (the original crashes)");
        let b = r.bounds;
        let (cx, cz) = (self.city_cells_x(), self.city_cells_z());
        let x_left = b.x1.wrapping_add(if b.x1 > 0 { -1 } else { 0 });
        let x_right = b.x2.wrapping_add(i32::from(b.x2 < cx.wrapping_sub(1)));
        let z_top = b.y1.wrapping_add(if b.y1 > 0 { -1 } else { 0 });
        let z_bottom = b.y2.wrapping_add(i32::from(b.y2 < cz.wrapping_sub(1)));
        let init = i32::from(self.lay_streets() ^ 1);
        let mut bc = [init; 4];
        let mut cost = [0i32; 4];
        if b.x1 <= b.x2 {
            let mut x = b.x1;
            loop {
                let i = x.wrapping_sub(b.x1).cast_unsigned();
                if row_bit(&r, i, 0) {
                    examine(x, z_top, &mut bc[0], &mut cost[0]);
                }
                if row_bit(&r, i, b.y2.wrapping_sub(b.y1).cast_unsigned()) {
                    examine(x, z_bottom, &mut bc[2], &mut cost[2]);
                }
                if x >= b.x2 {
                    break;
                }
                x += 1;
            }
        }
        if b.y1 <= b.y2 {
            let mut z = b.y1;
            loop {
                let j = z.wrapping_sub(b.y1).cast_unsigned();
                if row_bit(&r, 0, j) {
                    examine(x_left, z, &mut bc[3], &mut cost[3]);
                }
                if row_bit(&r, b.x2.wrapping_sub(b.x1).cast_unsigned(), j) {
                    examine(x_right, z, &mut bc[1], &mut cost[1]);
                }
                if z >= b.y2 {
                    break;
                }
                z += 1;
            }
        }
        self.put_boundary_cost_0(cost[0].cast_unsigned());
        self.put_boundary_cost_1(cost[1]);
        self.put_boundary_cost_2(cost[2]);
        self.put_boundary_cost_3(cost[3]);
        self.put_boundary_conditions(bc);
        let (mut best, mut max) = (-1i32, i32::MIN);
        for (i, &c) in cost.iter().enumerate() {
            if c > max {
                max = c;
                best = i.trunc::<i32>();
            }
        }
        let other = match best {
            0 | 2 => {
                if cost[1] <= cost[3] {
                    3
                } else {
                    1
                }
            }
            1 | 3 => {
                if cost[0] <= cost[2] {
                    2
                } else {
                    0
                }
            }
            _ => -1,
        };
        self.put_flags_12c(1);
        self.put_inner_side(best);
        self.put_outer_side(other);
        let swapped = self.lay_streets() != 0
            && (self.zone_type().cast_unsigned()).wrapping_sub(1) <= 1
            && b.x2.wrapping_sub(b.x1) >= 2
            && b.y2.wrapping_sub(b.y1) >= 2;
        if swapped {
            self.put_flags_12c(0);
            self.put_outer_side(best);
            self.put_inner_side(other);
        }
        let side = self.outer_side();
        if self.swap_layout() == 0 {
            return;
        }
        self.put_flags_12c(u8::from(swapped));
        self.put_outer_side(self.inner_side());
        self.put_inner_side(side);
    }

    /// Builds a region with the same bounds where a cell of `src` is set when it is not a network of the current zone type, not water, and either free (no lot) or holding a lot that does not fit the zone type. Lots that do not fit are deleted, and a cell with a fitting lot is cleared.
    /// Without a configuration, zone types 1 to 6 are both accepted.
    pub fn create_parcellizable_region(&self, src: &CellRegion<i32>) -> CellRegion<i32> {
        let b = src.bounds;
        let mut cm = framework::landfill_zone::BoolCellMap::new(
            b.x2.wrapping_add(1).wrapping_sub(b.x1).cast_unsigned(),
            b.y2.wrapping_add(1).wrapping_sub(b.y1).cast_unsigned(),
            false,
        );
        let mut out = CellRegion::<i32> {
            bounds: b,
            unused_10: 0,
            width: cm.size_x,
            height: cm.size_z,
            row_word_count: cm.words,
            rows: std::mem::take(&mut cm.cells),
        };
        if b.x2 < b.x1 {
            return out;
        }
        let zt = self.zone_type();
        let mut i: i32 = 0;
        loop {
            let x = i.wrapping_add(b.x1);
            if b.y2 >= b.y1 {
                let mut j: i32 = 0;
                loop {
                    let z = b.y1.wrapping_add(j);
                    let word = (j.cast_unsigned() >> 5) as usize;
                    let bit = 1u32.wrapping_shl(j.cast_unsigned());
                    if row_bit(src, i.cast_unsigned(), j.cast_unsigned())
                        && (zt == 0
                            || !ZoneDeveloperInterface::exists_network_of_type(self, x, z, LOT_CELL_NETWORK_MASK))
                        && !ZoneDeveloperInterface::is_cell_water(self, x, z)
                    {
                        let lot = if self.not_highlighting() == 0 && !self.does_cell_have_lot(x, z) {
                            None
                        } else {
                            LotManager::get_lot(self, x, z, false)
                        };
                        let set = match lot {
                            None => true,
                            Some(lot) => {
                                let fits = match lot.get_lot_configuration() {
                                    None => {
                                        (zt.cast_unsigned()).wrapping_sub(1) <= 5
                                            && (lot.get_zone_type().cast_unsigned()).wrapping_sub(1) < 6
                                    }
                                    Some(cfg) => cfg.is_compatible_with_zone_type(zt),
                                };
                                if !fits {
                                    LotManager::delete_lot(self, Some(&lot));
                                }
                                !fits
                            }
                        };
                        let w = &mut out.rows[i.wrap::<usize>()][word];
                        if set {
                            *w |= bit;
                        } else {
                            *w &= !bit;
                        }
                    }
                    let more = j < b.y2.wrapping_sub(b.y1);
                    j = j.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = i < b.x2.wrapping_sub(b.x1);
            i = i.wrapping_add(1);
            if !more {
                break;
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-04c: the lot size (DetermineLotSize), the street extension and the jog streets
// (ExistsConnectionOfType, ExtendAsStreets, LayInJogStreets) and the zone subdivision
// (ExtractConnectedCells, SubdivideTheZone).

/// Network flag for each network type: one bit per type.
pub const K_FLAG_FOR_NETWORK_TYPE: [u32; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
/// `d_100a18dbc`: the `ConnectsToNeighbor` index of the edges 0..3 (`ExistsConnectionOfType`).
const EDGE_NEIGHBOR: [i32; 4] = [1, 2, 3, 0];
/// Developer types compared when sizing a lot: R$, R$$ and R$$$ for zones 1 to 3, and CS$, CS$$, CS$$$, CO$$ and CO$$$ for zones 4 to 6, in the order checked.
const LOT_SIZE_RES_DEVELOPERS: [u32; 3] = [0x1010, 0x1020, 0x1030];
const LOT_SIZE_COM_DEVELOPERS: [u32; 5] = [0x3110, 0x3120, 0x3130, 0x3320, 0x3330];
/// `LayInJogStreets`' crossing networks (mask, type): one connecting along the side stops it.
const JOG_BLOCKERS: [(u32, u32); 5] = [(64, 6), (1, 0), (1024, 10), (8, 3), (2048, 11)];

use framework::cast::*;
use framework::x86::cvttss2si as cvtt_ss;

/// Host operations needed to test road connections between cells.
pub trait ConnectionHost {
    /// Looks up the network at a cell with the given mask. When one exists, asks whether it connects to the neighbour in the given type; returns None when there is no network.
    fn network_connects(&self, x: i32, z: i32, mask: u32, neighbor: i32, ty: u32) -> Option<bool>;
    fn flag_12d(&self) -> u8;
    /// OccupantExists(x, z, mask, flags) of the street tool (`street_tool`, when `street` is set)
    /// or of the dirt road tool (`dirt_road_tool`). Returns the tool's flag word when an occupant
    /// exists, `None` otherwise.
    fn tool_occupant_exists(&self, street: bool, x: i32, z: i32, mask: u32) -> Option<u32>;
}

/// Maps edges 0 to 3 to neighbours 1, 2, 3 and 0 (anything else maps to -1). A network with the mask at the cell that connects to that neighbour for the type counts as a connection.
/// Otherwise, for a street or dirt road mask (0x808) with the dezone flag clear, the street tool's draft (occupant check with 8) or the dirt road draft (0x800) answers, using the flag byte at neighbour shifted left by 3. The shift is masked to 5 bits, so neighbour -1 reads byte 3.
pub fn exists_connection_of_type_in<H: ConnectionHost + ?Sized>(
    h: &H,
    x: i32,
    z: i32,
    mask: u32,
    edge: i32,
    ty: u32,
) -> bool {
    let neighbor = if (edge.cast_unsigned()) <= 3 { EDGE_NEIGHBOR[edge.wrap::<usize>()] } else { -1 };
    if h.network_connects(x, z, mask, neighbor, ty) == Some(true) {
        return true;
    }
    if mask & 0x808 == 0 || h.flag_12d() != 0 {
        return false;
    }
    let Some(flags) = h.tool_occupant_exists(true, x, z, 8).or_else(|| h.tool_occupant_exists(false, x, z, 0x800))
    else {
        return false;
    };
    let shift = u32::from((neighbor.trunc::<u8>()).wrapping_shl(3));
    flags & 0xffu32.wrapping_shl(shift) != 0
}

/// Host operations needed to extend streets and lay jog streets.
pub trait StreetHost {
    /// ExistsNetworkOfType(x, z, mask): ZoneDeveloperInterface slot 8, a virtual call on this.
    fn street_exists_network(&self, x: i32, z: i32, mask: u32) -> bool;
    /// Reports whether the cell connects to the neighbour on the given edge for a network type.
    fn street_exists_connection(&self, x: i32, z: i32, mask: u32, edge: i32, ty: u32) -> bool;
    /// Draws a street between two cells; the flag controls whether it is laid as singles.
    fn street_draw(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool);
    /// The `CellCountX` of the city (`city`).
    fn street_city_cell_count_x(&self) -> i32;
    /// The `CellCountZ` of the city (`city`).
    fn street_city_cell_count_z(&self) -> i32;
}

/// For each cell of the rect (x then z) with a network of the type's flag, counts edges 0 to 3 that connect to a road (type 0), one-way road (10), street (3), dirt road (11) or, on cells with x + z odd, an avenue (6), stopping at the second.
/// A cell with exactly one gets a street to the far side of the rect: edge 0 to z2, 1 to x1, 2 to z1, 3 to x2. No street is drawn when the far side is the cell itself.
pub fn extend_as_streets_in<H: StreetHost + ?Sized>(h: &H, r: &GridRect<i32>, ty: u32) {
    let mut x = r.x1;
    if x > r.x2 {
        return;
    }
    let flag = K_FLAG_FOR_NETWORK_TYPE[ty as usize];
    loop {
        let mut z = r.y1;
        if z <= r.y2 {
            loop {
                if h.street_exists_network(x, z, flag) {
                    let odd = (z.wrapping_add(x) & 1) != 0;
                    let (mut count, mut edge, mut last) = (0i32, u32::MAX, u32::MAX);
                    let total = loop {
                        edge = edge.wrapping_add(1);
                        let e = edge.cast_signed();
                        let c = |t: u32| h.street_exists_connection(x, z, flag, e, t);
                        if c(0) || c(10) || c(3) || c(11) || (odd && c(6)) {
                            if count > 0 {
                                break count + 1;
                            }
                            count += 1;
                            last = edge;
                        }
                        if edge >= 3 {
                            break count;
                        }
                    };
                    if total == 1 {
                        let (tx, tz) = match last {
                            0 => (x, r.y2),
                            1 => (r.x1, z),
                            2 => (x, r.y1),
                            3 => (r.x2, z),
                            _ => (x, z),
                        };
                        if !(x == tx && z == tz) {
                            h.street_draw(x, z, tx, tz, false);
                        }
                    }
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

/// Checks the row or column just outside each side of the rect, in order: z1 - 1 when z1 > 0, z2 + 1 when z2 is before the last row, x1 - 1 when x1 > 0, and x2 + 1 when x2 is before the last column.
/// A cell there with a network of the type whose only connection of that type (counting stops at 2) points at the rect (edges 0, 2, 3, 1 for the four sides) requests a jog street. A road, one-way road, street, dirt road or avenue at a cell connecting along the side cancels that side's request.
/// A side that reaches its end with a request gets a jog street, laid as singles, on the rect's own first or last row or column.
pub fn lay_in_jog_streets_in<H: StreetHost + ?Sized>(h: &H, r: &GridRect<i32>, ty: u32) {
    let flag = K_FLAG_FOR_NETWORK_TYPE[ty as usize];
    let single = |x: i32, z: i32| -> Option<u32> {
        let (mut count, mut edge, mut last) = (0i32, u32::MAX, u32::MAX);
        loop {
            edge = edge.wrapping_add(1);
            if h.street_exists_connection(x, z, flag, edge.cast_signed(), ty) {
                count += 1;
                if count > 1 {
                    break;
                }
                last = edge;
            }
            if edge >= 3 {
                break;
            }
        }
        (count == 1).then_some(last)
    };
    let blocked = |x: i32, z: i32, a: i32, b: i32| -> bool {
        JOG_BLOCKERS.iter().any(|&(m, t)| {
            h.street_exists_network(x, z, m)
                && (h.street_exists_connection(x, z, m, a, t) || h.street_exists_connection(x, z, m, b, t))
        })
    };
    // One side: cells `cell(i)` for i in from..=to; Some(jog) when it reached the end.
    let side = |from: i32,
                to: &dyn Fn() -> i32,
                cell: &dyn Fn(i32) -> (i32, i32),
                jog_edge: u32,
                a: i32,
                b: i32|
     -> Option<bool> {
        let mut i = from;
        let mut jog = false;
        loop {
            let (x, z) = cell(i);
            if h.street_exists_network(x, z, flag) {
                if single(x, z) == Some(jog_edge) {
                    jog = true;
                }
                if blocked(x, z, a, b) {
                    return None;
                }
            }
            let more = i < to();
            i = i.wrapping_add(1);
            if !more {
                return Some(jog);
            }
        }
    };
    if r.y1 > 0 && r.x1 <= r.x2 {
        let z = r.y1.wrapping_sub(1);
        if side(r.x1, &|| r.x2, &|x| (x, z), 0, 3, 1) == Some(true) {
            h.street_draw(r.x1, r.y1, r.x2, r.y1, true);
        }
    }
    if r.y2 < h.street_city_cell_count_z().wrapping_sub(1) && r.x1 <= r.x2 {
        let z = r.y2.wrapping_add(1);
        if side(r.x1, &|| r.x2, &|x| (x, z), 2, 3, 1) == Some(true) {
            h.street_draw(r.x1, r.y2, r.x2, r.y2, true);
        }
    }
    if r.x1 > 0 && r.y1 <= r.y2 {
        let x = r.x1.wrapping_sub(1);
        if side(r.y1, &|| r.y2, &|z| (x, z), 3, 0, 2) == Some(true) {
            h.street_draw(r.x1, r.y1, r.x1, r.y2, true);
        }
    }
    if r.x2 >= h.street_city_cell_count_x().wrapping_sub(1) || r.y1 > r.y2 {
        return;
    }
    let x = r.x2.wrapping_add(1);
    if side(r.y1, &|| r.y2, &|z| (x, z), 1, 0, 2) == Some(true) {
        h.street_draw(r.x2, r.y1, r.x2, r.y2, true);
    }
}

/// Host operations used to size a lot.
pub trait LotSizeHost {
    type Dev;
    type Cfg;
    /// Converts a zone type to its density level.
    fn density(&self, zone: i32) -> u32;
    /// The building development sim (`building_development_sim`) GetDeveloper(DeveloperType).
    fn developer(&self, ty: u32) -> Self::Dev;
    /// EstimateDesirability(x, z).
    fn estimate_desirability(&self, d: &Self::Dev, x: i32, z: i32) -> i32;
    /// `GetSourceDemand`, then its `QueryActiveDemandValue`.
    fn active_demand(&self, d: &Self::Dev) -> f32;
    /// Whether the growth and decline lists are valid (`GrowthAndDeclineListsAreValid`).
    fn lists_valid(&self, d: &Self::Dev) -> bool;
    /// `GetGrowthList`.
    fn growth_list(&self, d: &Self::Dev) -> Vec<GrowthDeveloper_GrowthItem>;
    /// `GetDesirabilityMap`, then its GetTractValue(x, z).
    fn desirability_tract_value(&self, d: &Self::Dev, x: i32, z: i32) -> i16;
    /// `GetDesirabilityMap`, then its `GetTractShift`.
    fn desirability_tract_shift(&self, d: &Self::Dev) -> i32;
    /// `GetPurpose`.
    fn purpose(&self, d: &Self::Dev) -> i32;
    /// `GetWealth`.
    fn wealth(&self, d: &Self::Dev) -> i32;
    /// The lot configuration manager's `GetLotConfigurationsByFilter` with a lot filter(purpose,
    /// wealth, stage), in the order the configurations were created.
    fn lot_configurations(&self, purpose: i32, wealth: i32, stage: i32) -> Vec<Self::Cfg>;
    /// `GetPrimaryBuildingConfigurationObject`: None when null, else its ids.
    fn primary_building_ids(&self, c: &Self::Cfg) -> Option<Vec<u32>>;
    /// GetSize(a, b).
    fn cfg_size(&self, c: &Self::Cfg) -> (u32, u32);
    /// Releases the configuration.
    fn cfg_release(&self, c: Self::Cfg);
    /// GetBuildingTypesByFamily(set, family), in the `unordered_set`'s order.
    fn building_types_by_family(&self, family: u32) -> Vec<u32>;
    /// GetBuildingProfile(type): purpose, wealth and the u16 that follows them.
    fn building_profile(&self, id: u32) -> (u32, u32, u16);
}

/// Sizes the lot for a rect. At its centre, the residential (zones 1 to 3) or commercial (zones 4 to 6) developer with the highest 16-bit desirability wins; ties go to higher truncated demand, then the first.
/// Its growth list gives the highest stage whose tract value is above that desirability (1 by default; the list is cut at the first entry that is not). Candidate lot configurations for its purpose, wealth and stage (depth 2 or 3, width up to 3, depth 2 only for C$$ and C$$$) that match existing buildings of the same purpose and wealth are scored by how close their area-scaled average size is to the demand. The closest sets the lot size, defaulting to 2x2.
/// The depth range spans configurations whose width divides the chosen width, widened to 3 when closer than 2. The final value is 7, 6 or 5 for low, medium or high density; for residential it is 3x, 2.5x or 2x the depth.
pub fn determine_lot_size_in<H: LotSizeHost + ?Sized>(
    h: &H,
    zone: i32,
    rect: &GridRect<i32>,
    sizes: &mut [u32; 4],
    f128: &mut i32,
) {
    let density = h.density(zone);
    let cx = rect.x2.wrapping_add(rect.x1) / 2;
    let cz = rect.y2.wrapping_add(rect.y1) / 2;
    let zu = zone.cast_unsigned();
    // [-0x50]: C$$ and C$$$ skip lots deeper than 2.
    let (types, deep_c): (&[u32], bool) = if zu.wrapping_sub(1) < 3 {
        (&LOT_SIZE_RES_DEVELOPERS, false)
    } else if zu.wrapping_sub(5) < 2 {
        (&LOT_SIZE_COM_DEVELOPERS, true)
    } else if zu == 4 {
        (&LOT_SIZE_COM_DEVELOPERS, false)
    } else {
        (&[], false)
    };
    let mut best: Option<H::Dev> = None;
    let (mut best_d, mut best_dem) = (0i16, 0i32);
    for &t in types {
        let d = h.developer(t);
        let des = h.estimate_desirability(&d, cx, cz).trunc::<i16>();
        let dem = cvtt_ss(h.active_demand(&d));
        if best.is_none() || des > best_d || (des == best_d && dem > best_dem) {
            best = Some(d);
            best_d = des;
            best_dem = dem;
        }
    }
    let mut stage = 1i32;
    if let Some(d) = &best
        && h.lists_valid(d)
    {
        for item in h.growth_list(d) {
            if best_d >= h.desirability_tract_value(d, item.x, item.z) {
                break;
            }
            stage = item.flag;
        }
    }
    let configs: Vec<H::Cfg> = match &best {
        Some(d) => {
            let (p, w) = (h.purpose(d), h.wealth(d));
            h.lot_configurations(p, w, stage)
        }
        None => Vec::new(),
    };
    let mut chosen: Option<usize> = None;
    if let Some(d) = &best {
        let mut best_diff = i32::MAX;
        for (i, c) in configs.iter().enumerate() {
            let Some(ids) = h.primary_building_ids(c) else { continue };
            let (a0, a1) = h.cfg_size(c);
            if a0 <= 0 || (a1 > 2 && deep_c) || a0 > 3 || a1 & !1 != 2 || ids.is_empty() {
                continue;
            }
            let (mut lo, mut hi) = (i32::MAX, i32::MIN);
            for &family in &ids {
                for id in h.building_types_by_family(family) {
                    let (p, w, cap) = h.building_profile(id);
                    if p.cast_signed() != h.purpose(d) || w.cast_signed() != h.wealth(d) {
                        continue;
                    }
                    lo = lo.min(i32::from(cap));
                    hi = hi.max(i32::from(cap));
                }
            }
            if lo == i32::MAX {
                continue;
            }
            let shift = h.desirability_tract_shift(d).cast_unsigned();
            let mid = lo.wrapping_add(hi) / 2;
            let cells = (1u32.wrapping_shl(shift).wrapping_shl(shift)).cast_signed().to_f32_lossy();
            let per_lot = cells / (i64::from(a1.wrapping_mul(a0)).to_f32_lossy());
            let est = mid.to_f32_lossy() * per_lot;
            let diff = cvtt_ss(est).wrapping_sub(best_dem).wrapping_abs();
            if diff < best_diff {
                chosen = Some(i);
            }
            best_diff = best_diff.min(diff);
        }
    }
    if let Some(i) = chosen {
        let (a, b) = h.cfg_size(&configs[i]);
        sizes[0] = a;
        sizes[1] = b;
    } else {
        sizes[0] = 2;
        sizes[1] = 2;
    }
    sizes[2] = sizes[1];
    sizes[3] = sizes[1];
    for c in configs {
        let (a0, a1) = h.cfg_size(&c);
        if sizes[0].is_multiple_of(a0) {
            if a1 < sizes[2] {
                sizes[2] = a1;
            }
            if a1 > sizes[3] {
                sizes[3] = a1;
            }
        }
        h.cfg_release(c);
    }
    if sizes[3].wrapping_sub(sizes[2]) <= 1 {
        let v = if sizes[2] > 2 { sizes[3].wrapping_sub(2) } else { 1 };
        sizes[2] = v;
        sizes[3] = v.wrapping_add(2);
    }
    if let Some(d) = &best
        && h.purpose(d) == 1
    {
        match density {
            1 => *f128 = sizes[1].wrapping_mul(3).cast_signed(),
            2 => *f128 = ((f64::from(sizes[1]) * 2.5).trunc_sat::<i64>()).trunc::<i32>(),
            3 => *f128 = sizes[1].wrapping_mul(2).cast_signed(),
            _ => {}
        }
        return;
    }
    if density.wrapping_sub(1) <= 2 {
        *f128 = 8i32.wrapping_sub(density.cast_signed());
    }
}

/// Collects the cells 4-connected to (x, z) that share its bit, by breadth-first search over right, down, left and up neighbours. They move into a new region with the same bounds, with the opposite value set, and are flipped in `region`.
pub fn extract_connected_cells(region: &mut CellRegion<i32>, x: i32, z: i32) -> CellRegion<i32> {
    let (xu, zu) = (x.cast_unsigned(), z.cast_unsigned());
    let m0 = 1u32.wrapping_shl(zu);
    let w0 = region.rows[xu as usize][(zu >> 5) as usize];
    let set = w0 & m0 != 0;
    region.rows[xu as usize][(zu >> 5) as usize] = if set { w0 & !m0 } else { w0 | m0 };
    let b = region.bounds;
    let mut cm = framework::landfill_zone::BoolCellMap::new(
        b.x2.wrapping_add(1).wrapping_sub(b.x1).cast_unsigned(),
        b.y2.wrapping_add(1).wrapping_sub(b.y1).cast_unsigned(),
        !set,
    );
    let mut out = CellRegion::<i32> {
        bounds: b,
        unused_10: 0,
        width: cm.size_x,
        height: cm.size_z,
        row_word_count: cm.words,
        rows: std::mem::take(&mut cm.cells),
    };
    let put = |rows: &mut Vec<Vec<u32>>, i: u32, j: u32, value: bool| {
        let w = &mut rows[i as usize][(j >> 5) as usize];
        let m = 1u32.wrapping_shl(j);
        if value {
            *w |= m;
        } else {
            *w &= !m;
        }
    };
    put(&mut out.rows, xu, zu, set);
    let mut queue = std::collections::VecDeque::from([(xu, zu)]);
    while let Some((cx, cz)) = queue.pop_front() {
        for (nx, nz) in
            [(cx.wrapping_add(1), cz), (cx, cz.wrapping_add(1)), (cx.wrapping_sub(1), cz), (cx, cz.wrapping_sub(1))]
        {
            if region.width > nx && region.height > nz && row_bit(region, nx, nz) == set {
                put(&mut region.rows, nx, nz, !set);
                put(&mut out.rows, nx, nz, set);
                queue.push_back((nx, nz));
            }
        }
    }
    out
}

/// Each set cell of `p` (x then z) starts an extraction of its connected cells, compressed and pushed to `out`, using the width and height w and h. If `out` is empty at the end, `p` itself is kept compressed; otherwise it is dropped.
pub fn subdivide_the_zone_in(mut p: CellRegion<i32>, w: i32, h: i32, out: &mut Vec<CellRegion<i32>>) {
    let mut i = 0i32;
    while i < w {
        let mut j = 0i32;
        while j < h {
            if row_bit(&p, i.cast_unsigned(), j.cast_unsigned()) {
                let mut r = extract_connected_cells(&mut p, i, j);
                compress_region(&mut r);
                out.push(r);
            }
            j += 1;
        }
        i += 1;
    }
    if out.is_empty() {
        compress_region(&mut p);
        out.push(p);
    }
}

impl ConnectionHost for ZoneDeveloper {
    fn network_connects(&self, x: i32, z: i32, mask: u32, neighbor: i32, ty: u32) -> Option<bool> {
        self.get_network(x, z, mask).map(|n| n.connects_to_neighbor(neighbor, NetworkManager_eNetworkType(ty)))
    }
    fn flag_12d(&self) -> u8 {
        self.not_highlighting()
    }
    fn tool_occupant_exists(&self, street: bool, x: i32, z: i32, mask: u32) -> Option<u32> {
        let t = if street { self.street_tool.borrow().clone() } else { self.dirt_road_tool.borrow().clone() };
        let mut flags = 0u32;
        t.expect("this+0x80/+0x78 null (the original crashes)").occupant_exists(x, z, mask, &mut flags).then_some(flags)
    }
}

impl StreetHost for ZoneDeveloper {
    fn street_exists_network(&self, x: i32, z: i32, mask: u32) -> bool {
        ZoneDeveloperInterface::exists_network_of_type(self, x, z, mask)
    }
    fn street_exists_connection(&self, x: i32, z: i32, mask: u32, edge: i32, ty: u32) -> bool {
        exists_connection_of_type_in(self, x, z, mask, edge, ty)
    }
    fn street_draw(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool) {
        self.draw_street(x1, z1, x2, z2, singles);
    }
    fn street_city_cell_count_x(&self) -> i32 {
        self.city.borrow().clone().expect("this+0x40 null (the original crashes)").cell_count_x()
    }
    fn street_city_cell_count_z(&self) -> i32 {
        self.city.borrow().clone().expect("this+0x40 null (the original crashes)").cell_count_z()
    }
}

impl ZoneDeveloper {
    fn lot_size_bds(&self) -> Rc<dyn BuildingDevelopmentSimulatorInterface> {
        self.building_development_sim.borrow().clone().expect("this+0x38 null (the original crashes)")
    }
}

impl LotSizeHost for ZoneDeveloper {
    type Dev = Rc<dyn GrowthDeveloperInterface>;
    type Cfg = Rc<dyn LotConfigurationInterface>;
    fn density(&self, zone: i32) -> u32 {
        av_iface::services::ctx()
            .building_occupant_statics()
            .convert_zone_to_density(ZoneManager_ZoneType(zone.cast_unsigned()))
    }
    fn developer(&self, ty: u32) -> Self::Dev {
        self.lot_size_bds()
            .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(ty))
            .expect("GetDeveloper null (the original crashes)")
    }
    fn estimate_desirability(&self, d: &Self::Dev, x: i32, z: i32) -> i32 {
        d.estimate_desirability(x, z)
    }
    fn active_demand(&self, d: &Self::Dev) -> f32 {
        d.get_source_demand().expect("GetSourceDemand null (the original crashes)").query_active_demand_value()
    }
    fn lists_valid(&self, d: &Self::Dev) -> bool {
        d.growth_and_decline_lists_are_valid()
    }
    fn growth_list(&self, d: &Self::Dev) -> Vec<GrowthDeveloper_GrowthItem> {
        d.get_growth_list()
    }
    fn desirability_tract_value(&self, d: &Self::Dev, x: i32, z: i32) -> i16 {
        d.get_desirability_map().expect("GetDesirabilityMap null (the original crashes)").get_tract_value(x, z)
    }
    fn desirability_tract_shift(&self, d: &Self::Dev) -> i32 {
        d.get_desirability_map().expect("GetDesirabilityMap null (the original crashes)").get_tract_shift()
    }
    fn purpose(&self, d: &Self::Dev) -> i32 {
        d.get_purpose()
    }
    fn wealth(&self, d: &Self::Dev) -> i32 {
        d.get_wealth()
    }
    fn lot_configurations(&self, purpose: i32, wealth: i32, stage: i32) -> Vec<Self::Cfg> {
        let lcm = ctx().lot_configuration_manager();
        let filter: Rc<dyn LotConfigurationFilterInterface> = ZoneDeveloperLotFilter::new(purpose, wealth, stage);
        let mut set: framework::libcxx::UnorderedSet<
            framework::libcxx::ByAddress<Rc<dyn LotConfigurationInterface>>,
            LotConfigurationHash,
        > = framework::libcxx::UnorderedSet::new();
        lcm.get_lot_configurations_by_filter(&mut set, Some(&filter));
        configurations_in_creation_order(&set)
    }
    fn primary_building_ids(&self, c: &Self::Cfg) -> Option<Vec<u32>> {
        let o = c.get_primary_building_configuration_object()?;
        Some(o.ids.clone())
    }
    fn cfg_size(&self, c: &Self::Cfg) -> (u32, u32) {
        let (mut a, mut b) = (0u32, 0u32);
        c.get_size(&mut a, &mut b);
        (a, b)
    }
    fn cfg_release(&self, c: Self::Cfg) {
        drop(c);
    }
    fn building_types_by_family(&self, family: u32) -> Vec<u32> {
        let mut set: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
        self.lot_size_bds().get_building_types_by_family(&mut set, family);
        set.iter().copied().collect()
    }
    fn building_profile(&self, id: u32) -> (u32, u32, u16) {
        let p = self.lot_size_bds().get_building_profile(id);
        (p.purpose, p.wealth, p.word_8.trunc::<u16>())
    }
}

/// The filtered lot configurations in the order they were created. The original walks its
/// pointer-keyed hash set, whose order follows heap addresses; the port walks creation order
/// instead, so the lot-size pick between configurations with the same score is the same on every
/// run.
pub(crate) fn configurations_in_creation_order(
    set: &framework::libcxx::UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
) -> Vec<Rc<dyn LotConfigurationInterface>> {
    let ordered: BTreeSet<framework::libcxx::ByCreation<Rc<dyn LotConfigurationInterface>>> =
        set.iter().map(|c| crate::tract_developer::configuration_key(c.0.clone())).collect();
    ordered.into_iter().map(|c| c.0).collect()
}

impl ZoneDeveloper {
    /// Sizes lots for the rect using the current zone type. See [`determine_lot_size_in`].
    pub fn determine_lot_size(&self, rect: &GridRect<i32>) {
        let mut sizes = [self.lot_size_x(), self.lot_size_z(), self.size_threshold_low(), self.size_threshold_high()];
        let mut f128 = self.rows_between_cross_streets();
        determine_lot_size_in(self, self.zone_type(), rect, &mut sizes, &mut f128);
        self.put_lot_size_x(sizes[0]);
        self.put_lot_size_z(sizes[1]);
        self.put_size_threshold_low(sizes[2]);
        self.put_size_threshold_high(sizes[3]);
        self.put_rows_between_cross_streets(f128);
    }

    /// See [`exists_connection_of_type_in`].
    pub fn exists_connection_of_type(
        &self,
        x: i32,
        z: i32,
        mask: u32,
        edge: i32,
        ty: NetworkManager_eNetworkType,
    ) -> bool {
        exists_connection_of_type_in(self, x, z, mask, edge, ty.0)
    }

    /// See [`extend_as_streets_in`].
    pub fn extend_as_streets(&self, rect: &GridRect<i32>, ty: NetworkManager_eNetworkType) {
        extend_as_streets_in(self, rect, ty.0);
    }

    /// See [`lay_in_jog_streets_in`].
    pub fn lay_in_jog_streets(&self, rect: &GridRect<i32>, ty: NetworkManager_eNetworkType) {
        lay_in_jog_streets_in(self, rect, ty.0);
    }

    /// Creates the parcellizable region of `region`, then subdivides it using the region's width and height. The new regions are collected in a Vec of owned regions.
    pub fn subdivide_the_zone(&self, region: &CellRegion<i32>, out: &mut Vec<CellRegion<i32>>) {
        let p = self.create_parcellizable_region(region);
        let (w, h) = {
            let r = self.zone_region();
            let r = r.as_ref().expect("this+0x138 null (the original crashes)");
            (r.width.cast_signed(), r.height.cast_signed())
        };
        subdivide_the_zone_in(p, w, h, out);
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-04d: Parcellize, OnZone/OnDezone, UpdateZoneType, the highlight textures, DeleteLot(s) and
// the small virtuals (ExistsNetworkOfType, IsCellWater, GetRandomLot, GetOccupantLot,
// GetLotVertexAltitudeAdjustmentRange).

/// Texture key for highlight textures: type 0x7ab50e44, group 0x0986135e. The instance is the boundary lot texture plus a fixed offset.
pub const HIGHLIGHT_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const HIGHLIGHT_TEXTURE_GROUP: u32 = 0x0986_135e;
/// Network masks: dezoning checks 0x808 and 0x1747 (5959), and highlight textures use 0x1f4f (8015).
const DEZONE_NETWORK_MASK: u32 = 0x808;
const DEZONE_KEEP_MASK: u32 = 0x1747;
const HIGHLIGHT_NETWORK_MASK: u32 = 0x1f4f;
/// Street types extended when zoning, in order: dirt road, street, one-way road, road, avenue.
const ON_ZONE_STREET_TYPES: [u32; 5] = [11, 3, 10, 0, 6];
/// Sentinel meaning no altitude adjustment: the largest finite f32.
const ADJUST_RANGE_NONE: u32 = 0x7f7f_ffff;
const ADJUST_RANGE_LOCKED: u32 = 0x4200_0000;

/// A BoolCellMap<bool>(x2 + 1 - x1, z2 + 1 - z1, false) with the bounds of `b` (`OnDezone`'s and
/// `UpdateZoneType`'s local region, `OnZone`'s copies).
fn blank_region(b: GridRect<i32>) -> CellRegion<i32> {
    let mut cm = framework::landfill_zone::BoolCellMap::new(
        b.x2.wrapping_add(1).wrapping_sub(b.x1).cast_unsigned(),
        b.y2.wrapping_add(1).wrapping_sub(b.y1).cast_unsigned(),
        false,
    );
    CellRegion::<i32> {
        bounds: b,
        unused_10: 0,
        width: cm.size_x,
        height: cm.size_z,
        row_word_count: cm.words,
        rows: std::mem::take(&mut cm.cells),
    }
}

/// `rows[x - x1][(z - z1) >> 5] |= 1 << (z - z1)` (no bounds test, as the original).
fn set_region_bit(r: &mut CellRegion<i32>, x: i32, z: i32) {
    let i = x.wrapping_sub(r.bounds.x1).cast_unsigned();
    let j = z.wrapping_sub(r.bounds.y1).cast_unsigned();
    r.rows[i as usize][(j >> 5) as usize] |= 1u32.wrapping_shl(j);
}

/// The cells of `r` in the original's order: z outer, x inner, from (x1, z1) to (max(x1, x2),
/// max(z1, z2)), only those with the bit (the `switch` loops of `OnDezone`, `UpdateZoneType`,
/// `UpdateHighlightTextures`).
fn region_cells(r: &CellRegion<i32>) -> Vec<(i32, i32)> {
    let b = r.bounds;
    let xm = if b.x1 > b.x2 { b.x1 } else { b.x2 };
    let zm = if b.y2 < b.y1 { b.y1 } else { b.y2 };
    let mut out = Vec::new();
    let mut z = b.y1;
    loop {
        let mut x = b.x1;
        loop {
            if region_bit(r, x, z) {
                out.push((x, z));
            }
            x = x.wrapping_add(1);
            if x > xm {
                break;
            }
        }
        z = z.wrapping_add(1);
        if z > zm {
            break;
        }
    }
    out
}

fn same_lot(a: &Rc<dyn LotInterface>, b: &Rc<dyn LotInterface>) -> bool {
    Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
}

/// Converts a coordinate to a cell index by scaling it by 1/16 and flooring. Flooring adds a magic constant to the float and reads the bits, subtracting 0.5 first. The result is corrected down by one when the integer, as a float, equals the scaled value. NaN keeps the first result.
pub fn occupant_cell_coord(v: f32) -> i32 {
    let c = v * 0.0625f32;
    let t = (c + -0.5f32) + 12_582_912.0f32;
    let b = t.to_bits().cast_signed();
    let lo = b.wrapping_sub(1_262_485_504);
    let hi = b.wrapping_sub(1_262_485_503);
    let hf = hi.to_f32_lossy();
    if c.is_nan() || hf.is_nan() || c != hf { lo } else { hi }
}

/// Scans the cells from max(x - 1, 0) up to x (clamped to the last column), and from max(z - 1, 0) up to z (clamped to the last row), collecting up to four distinct lots in first-seen order.
/// Both outputs start at `FLT_MAX` and become 32.0 when any of those lots has state 2 or more. The result is `FLT_MAX` straight away when the x range is empty.
pub fn lot_vertex_adjustment_range_in<T>(
    cells: (i32, i32),
    x: i32,
    z: i32,
    lot_at: &dyn Fn(i32, i32) -> Option<T>,
    same: &dyn Fn(&T, &T) -> bool,
    state: &dyn Fn(&T) -> i32,
) -> (f32, f32) {
    let none = f32::from_bits(ADJUST_RANGE_NONE);
    let x_minus = x.wrapping_sub(1);
    let z_minus = z.wrapping_sub(1);
    let mut xi = if x_minus < 0 { 0 } else { x_minus };
    let z_lo = if z_minus < 0 { 0 } else { z_minus };
    let x_hi = if cells.0 > x { x } else { cells.0.wrapping_sub(1) };
    let z_hi = if cells.1 > z { z } else { cells.1.wrapping_sub(1) };
    if xi > x_hi {
        return (none, none);
    }
    let mut lots: Vec<T> = Vec::new();
    loop {
        if z_lo <= z_hi {
            let mut zi = z_lo;
            loop {
                if let Some(l) = lot_at(xi, zi)
                    && !lots.iter().any(|q| same(q, &l))
                {
                    lots.push(l);
                }
                let more = zi < z_hi;
                zi = zi.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let more = xi < x_hi;
        xi = xi.wrapping_add(1);
        if !more {
            break;
        }
    }
    let (mut lo, mut hi) = (none, none);
    for l in &lots {
        if state(l) >= 2 {
            lo = f32::from_bits(ADJUST_RANGE_LOCKED);
            hi = lo;
        }
    }
    (lo, hi)
}

/// Looks up the boundary lot texture by the key f0*4096 + f4*256 + f8*16 + fc. When that key is absent, key 0 is tried; if that is also absent, the developer's fallback values are used.
pub fn boundary_lot_texture_in(
    rules: &BTreeMap<i32, BoundaryLotTextureRule>,
    bt: &[i32; 4],
    fallback: (u32, u8, bool),
) -> (u32, u8, bool) {
    let key = bt[3].wrapping_add(bt[2].wrapping_add(bt[1].wrapping_add(bt[0] << 4) << 4) << 4);
    match rules.get(&key).or_else(|| rules.get(&0)) {
        Some(r) => (r.texture, r.rotation, r.flip),
        None => fallback,
    }
}

/// What Parcellize reads from `this` (the lot size, thresholds, and the bounds of `zone_region`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ParcellizeFields {
    pub region: GridRect<i32>,
    /// The lot size (low, high dword of the 64-bit read).
    pub lot_size_x: u32,
    pub lot_size_z: u32,
    /// The size thresholds.
    pub size_threshold_low: u32,
    pub size_threshold_high: u32,
    /// The rows between cross streets.
    pub rows_between_cross_streets: u32,
    pub outer_side: u32,
    pub inner_side: u32,
    pub flags_12c: bool,
    pub not_highlighting: bool,
    pub lay_streets: bool,
    /// The boundary cost values, followed by the next two values (the original indexes `this +
    /// 0x158 + f16c * 4`).
    pub bc: [i32; 6],
}

/// What Parcellize calls: `CreateLotIfPossible` through the vtable (slot 33, `false, false, null`),
/// `CreateLotRemnants` and `DrawStreet` (direct), the city's CellCountX/Z (slots 93/94), the lot
/// developer's `AttemptAreaLevelling` (slot 21) and the lot's `SetVerticesAreLocked` (slot 69) and
/// Release.
pub trait ParcellizeHost {
    type Lot;
    fn pz_fields(&self) -> ParcellizeFields;
    fn pz_create_lot_if_possible(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Self::Lot>,
    ) -> bool;
    fn pz_create_lot_remnants(&self, x: i32, z: i32, w: i32, h: i32, facing: i32);
    fn pz_draw_street(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool);
    fn pz_cell_count_x(&self) -> i32;
    fn pz_cell_count_z(&self) -> i32;
    /// AttemptAreaLevelling(rect, 0.0f, true, true, `FLT_MAX`, null).
    fn pz_level(&self, r: &GridRect<i32>);
    fn pz_lock(&self, lot: &Self::Lot, locked: bool);
    fn pz_release(&self, lot: Self::Lot);
}

/// `v = (v + 1 + ((v + 1) >> 31)) >> 1` (signed halving of v + 1).
fn pz_half(v: u32) -> u32 {
    let x = v.wrapping_add(1);
    ((x.wrapping_add(x >> 31).cast_signed()) >> 1).cast_unsigned()
}

/// Lays out rows of lots along the inner axis (the side chosen by the layout flag), stepping rows along the outer axis. Lot widths are adjusted by thresholds near the region's end, and facings alternate.
/// Cross streets are laid every interval rows when the flag is set. Lots are kept with their vertices locked until the end. Uses 32-bit wrapping arithmetic, with unsigned comparisons where needed.
pub fn parcellize_in<H: ParcellizeHost + ?Sized>(h: &H) {
    let f = h.pz_fields();
    if f.outer_side > 3 {
        return;
    }
    let b = f.region;
    let (w, hh) = (f.lot_size_x.cast_signed(), f.lot_size_z.cast_signed());
    // cur[0] = l272.fc0 (x), cur[1] = l272.fc4 (z); i90/i98 = l272.f90/f98.
    let mut cur = [0i32; 2];
    let (f68, f78, i90, i98, fbc, f70, f60);
    let (
        lot_w,
        lot_d,
        axis_lo,
        mut axis_hi,
        inner_side,
        step_a,
        start_b,
        inner_dir,
        facing_a,
        start_c,
        outer_lo,
        outer_hi,
        row_step,
        col_step,
    );
    let neg = |hv: i32, lo: i32, hi: i32| {
        let span_len = hi.wrapping_sub(hv).wrapping_add(1);
        (if span_len < 0 { 0 } else { span_len }, 1i32.wrapping_sub(hv).wrapping_add(lo))
    };
    match f.outer_side {
        0 => {
            lot_w = w;
            lot_d = hh;
            axis_lo = b.x1;
            axis_hi = b.x2;
            inner_side = f.inner_side;
            f68 = b.x2;
            if inner_side == 3 {
                f78 = hh;
                step_a = hh;
                start_b = b.x1;
                inner_dir = 3;
                facing_a = 1;
                start_c = b.x1;
            } else {
                step_a = hh.wrapping_neg();
                (start_b, start_c) = neg(hh, b.x1, b.x2);
                f78 = -1;
                inner_dir = 1;
                facing_a = 3;
                axis_hi = start_b;
            }
            outer_lo = b.y1;
            outer_hi = b.y2;
            i90 = 0;
            i98 = 1;
            fbc = b.y2;
            f70 = b.y1;
            f60 = b.y1;
            row_step = w;
            col_step = w;
        }
        1 => {
            lot_d = w;
            row_step = hh;
            axis_lo = b.y1;
            axis_hi = b.y2;
            inner_side = f.inner_side;
            f68 = b.y2;
            if inner_side == 0 {
                f78 = hh;
                step_a = hh;
                start_b = b.y1;
                inner_dir = 0;
                facing_a = 2;
                start_c = b.y1;
            } else {
                step_a = hh.wrapping_neg();
                (start_b, start_c) = neg(hh, b.y1, b.y2);
                f78 = -1;
                facing_a = 0;
                axis_hi = start_b;
                inner_dir = 2;
            }
            col_step = w.wrapping_neg();
            f70 = b.x1;
            outer_lo = 1i32.wrapping_sub(w).wrapping_add(b.x1);
            fbc = b.x2;
            outer_hi = b.x2.wrapping_sub(w).wrapping_add(1);
            i90 = 1;
            i98 = 0;
            f60 = outer_hi;
            lot_w = -1;
        }
        2 => {
            row_step = w;
            lot_d = hh;
            axis_lo = b.x1;
            axis_hi = b.x2;
            inner_side = f.inner_side;
            if inner_side == 3 {
                f78 = hh;
                step_a = hh;
                start_b = b.x1;
                inner_dir = 3;
                facing_a = 1;
                start_c = b.x1;
            } else {
                step_a = hh.wrapping_neg();
                (start_b, start_c) = neg(hh, b.x1, b.x2);
                f78 = -1;
                inner_dir = 1;
                facing_a = 3;
                axis_hi = start_b;
            }
            f68 = b.x2;
            col_step = w.wrapping_neg();
            f70 = b.y1;
            outer_lo = 1i32.wrapping_sub(w).wrapping_add(b.y1);
            fbc = b.y2;
            outer_hi = b.y2.wrapping_sub(w).wrapping_add(1);
            i90 = 0;
            i98 = 1;
            f60 = outer_hi;
            lot_w = -1;
        }
        _ => {
            lot_d = w;
            row_step = hh;
            axis_lo = b.y1;
            axis_hi = b.y2;
            inner_side = f.inner_side;
            f68 = b.y2;
            if inner_side == 0 {
                f78 = hh;
                step_a = hh;
                start_b = b.y1;
                inner_dir = 0;
                facing_a = 2;
                start_c = b.y1;
            } else {
                step_a = hh.wrapping_neg();
                (start_b, start_c) = neg(hh, b.y1, b.y2);
                f78 = -1;
                inner_dir = 2;
                facing_a = 0;
                axis_hi = start_b;
            }
            outer_lo = b.x1;
            outer_hi = b.x2;
            i90 = 1;
            i98 = 0;
            fbc = b.x2;
            f70 = b.x1;
            f60 = b.x1;
            lot_w = lot_d;
            col_step = lot_d;
        }
    }
    let bcv = |i: u32| -> i32 { f.bc[i as usize] };
    let f54 = row_step;
    let edge_a = inner_side.wrapping_add(2) & 3;
    let f38 = if bcv(inner_side) == 1 {
        inner_dir
    } else if f.lay_streets {
        facing_a
    } else {
        inner_dir
    };
    let fa4 = u32::from(f.lay_streets);
    let fa0 = inner_dir;
    let edge_b = if f.lay_streets { inner_dir } else { facing_a };
    let f1c = if bcv(edge_a) == 1 { facing_a } else { edge_b };
    let mut edge_c = f60;
    let edge_d = outer_lo > edge_c || edge_c > outer_hi;
    if !edge_d {
        edge_c = f60;
        let mut cut_a = col_step.wrapping_add(edge_c);
        let mut cut_b = 0u8;
        loop {
            edge_c = (if cut_b & 1 != 0 { col_step } else { 0 }).wrapping_add(edge_c);
            if outer_lo > cut_a {
                break;
            }
            cut_b ^= 1;
            let cut_c = cut_a <= outer_hi;
            cut_a = cut_a.wrapping_add(col_step);
            if !cut_c {
                break;
            }
        }
    }
    let cut_d = f60;
    let thresh_a = if edge_c == cut_d { 0 } else { col_step };
    let mut lots: Vec<H::Lot> = Vec::new();
    cur[i98] = cut_d;
    if !edge_d {
        let f3c = fbc.wrapping_sub(f70).wrapping_add(1).cast_unsigned();
        let f84 = f68.wrapping_sub(axis_lo).wrapping_add(1).cast_unsigned();
        let thresh_b = edge_c.wrapping_sub(thresh_a);
        let adj_a = start_c > start_b || start_b > axis_hi;
        let f18 = f68.wrapping_add(1);
        let mut adj_b = lot_d;
        let mut adj_c = f54;
        let mut fa8: u32 = 0;
        let fac = axis_lo;
        let f34 = lot_d;
        let mut flip = start_b;
        let row_pos = adj_a;
        let mut row_end = false;
        let (a, bb, cross_pos) = (f.size_threshold_low, f.size_threshold_high, f.lot_size_z);
        loop {
            let mut cross_every = adj_b;
            cur[i90] = flip;
            if !row_pos {
                let mut fb0 = f38;
                loop {
                    let cross_count = adj_c;
                    let mut lot: Option<H::Lot> = None;
                    let facing_b = f18.wrapping_sub(flip).cast_unsigned();
                    let seg_a = (flip.wrapping_sub(axis_lo).cast_unsigned()).wrapping_add(cross_pos);
                    let mut seg_b: u32 = if step_a > 0 { facing_b } else { seg_a };
                    let mut f88: i32 = 0;
                    if seg_b.cast_signed() > 0 {
                        let seg_d = fa4;
                        let seg_c = f84;
                        let l40f = |seg_b: &mut u32| {
                            let vtx_a = (a << 1) | seg_d;
                            if *seg_b >= vtx_a {
                                if *seg_b < ((cross_pos << 1) | seg_d) {
                                    let vtx_b = u32::from(*seg_b > bb);
                                    *seg_b >>= vtx_b;
                                } else {
                                    *seg_b = cross_pos;
                                }
                            }
                        };
                        if f1c == facing_a {
                            if fb0 == fa0 {
                                if seg_b > bb {
                                    if seg_b < a << 1 {
                                    } else if seg_b >= (bb << 1).wrapping_sub(1) {
                                        if seg_b < a.wrapping_mul(3).wrapping_add(seg_d) {
                                            seg_b = pz_half(seg_b);
                                        } else if seg_b < cross_pos.wrapping_mul(3).wrapping_add(seg_d) {
                                            seg_b = ((seg_b.wrapping_add(1).cast_signed()) / 3).cast_unsigned();
                                        } else {
                                            seg_b = cross_pos;
                                        }
                                    } else {
                                        seg_b = pz_half(seg_b);
                                    }
                                }
                            } else {
                                l40f(&mut seg_b);
                            }
                        } else {
                            let vtx_a = (a << 1) | seg_d;
                            if fb0 == fa0 {
                                l40f(&mut seg_b);
                            } else if seg_b < vtx_a {
                                seg_b = if seg_b.cast_signed() > 1 { seg_b.wrapping_sub(1) } else { cross_pos };
                            } else if seg_b < ((cross_pos << 1) | seg_d) {
                                let run_end = seg_b.wrapping_sub(1);
                                if run_end > bb {
                                    seg_b >>= 1;
                                } else if seg_b.cast_signed() > 1 {
                                    seg_b = run_end;
                                } else {
                                    seg_b = cross_pos;
                                }
                            } else {
                                seg_b = cross_pos;
                            }
                        }
                        if seg_c <= bb {
                            seg_b = if f3c < ((f.lot_size_x << 1) | seg_d) { seg_c } else { seg_b };
                        }
                        if seg_b != cross_pos {
                            let run_len = match f.outer_side {
                                0 | 2 => {
                                    let d = (seg_b.cast_signed()).wrapping_sub(cross_every);
                                    cross_every = seg_b.cast_signed();
                                    d
                                }
                                1 | 3 => {
                                    let d = (seg_b.cast_signed()).wrapping_sub(cross_count);
                                    adj_c = seg_b.cast_signed();
                                    d
                                }
                                _ => 0,
                            };
                            f88 = run_len;
                            if step_a < 0 {
                                cur[i90] = flip.wrapping_sub(run_len);
                            }
                        }
                    }
                    let run_pos = adj_c;
                    let (run_step, run_idx) = (cur[0], cur[1]);
                    let mut rect = GridRect {
                        x1: run_step,
                        y1: run_idx,
                        x2: cross_every.wrapping_add(run_step).wrapping_sub(1),
                        y2: run_pos.wrapping_add(run_idx).wrapping_sub(1),
                    };
                    if !h.pz_create_lot_if_possible(run_step, run_idx, cross_every, adj_c, fb0, &mut lot) {
                        h.pz_create_lot_remnants(run_step, run_idx, cross_every, run_pos, fb0);
                    }
                    if step_a > 0 && f88 != 0 {
                        cur[i90] = cur[i90].wrapping_add(f88);
                    }
                    if fb0 == fa0 {
                        fb0 = facing_a;
                    } else {
                        if f.lay_streets {
                            let mut wrap_a = cur[i90];
                            let wrap_b = cur[i98];
                            let wrap_c = wrap_a.wrapping_add(f78);
                            cur[i90] = wrap_c;
                            if fac <= wrap_c && wrap_c <= f68 {
                                if wrap_b == f60 {
                                    cur[i98] = f70;
                                    let (wrap_d, wrap_e) = (cur[0], cur[1]);
                                    cur[i98] = fbc;
                                    h.pz_draw_street(wrap_d, wrap_e, cur[0], cur[1], wrap_c == fac || wrap_c == f68);
                                    row_end = true;
                                }
                                wrap_a = if step_a > 0 { wrap_a.wrapping_add(1) } else { wrap_a.wrapping_sub(1) };
                            }
                            cur[i90] = wrap_a;
                            cur[i98] = wrap_b;
                        }
                        fb0 = fa0;
                    }
                    if f.not_highlighting {
                        if rect.x1 < 0 {
                            rect.x1 = 0;
                        }
                        if rect.y1 < 0 {
                            rect.y1 = 0;
                        }
                        if rect.x2 >= h.pz_cell_count_x() {
                            rect.x2 = h.pz_cell_count_x().wrapping_sub(1);
                        }
                        if rect.y2 >= h.pz_cell_count_z() {
                            rect.y2 = h.pz_cell_count_z().wrapping_sub(1);
                        }
                        h.pz_level(&rect);
                    }
                    if let Some(l) = lot.take() {
                        h.pz_lock(&l, true);
                        lots.push(l);
                    }
                    flip = cur[i90].wrapping_add(step_a);
                    cur[i90] = flip;
                    if start_c > flip {
                        break;
                    }
                    let tail_a = flip <= axis_hi;
                    cross_every = f34;
                    adj_c = f54;
                    if !tail_a {
                        break;
                    }
                }
                flip = start_b;
                adj_b = f34;
                adj_c = f54;
            }
            // L10012f7fb: the cross streets.
            if f.lay_streets {
                let tail_b = f.lot_size_x;
                let tail_c = f.rows_between_cross_streets;
                let tail_d = row_end
                    && f.flags_12c
                    && f3c <= tail_b.wrapping_add(tail_c).wrapping_add(1)
                    && cur[i98] == thresh_b;
                let mid_a = fa8.wrapping_add(tail_b);
                fa8 = mid_a;
                if tail_d || mid_a >= tail_c {
                    let mut mid_b = cur[i98];
                    let mid_c = mid_b.wrapping_add(lot_w);
                    cur[i98] = mid_c;
                    let outside = tail_b.wrapping_add(f70.cast_unsigned()) > mid_c.cast_unsigned()
                        || mid_c.cast_unsigned() > (fbc.cast_unsigned()).wrapping_sub(tail_b);
                    if tail_d || !outside {
                        cur[i90] = fac;
                        let (mid_d, mid_e) = (cur[0], cur[1]);
                        cur[i90] = f68;
                        h.pz_draw_street(mid_d, mid_e, cur[0], cur[1], mid_c == f70 || mid_c == fbc);
                        mid_b = if col_step > 0 { mid_b.wrapping_add(1) } else { mid_b.wrapping_sub(1) };
                        fa8 = 0;
                    }
                    cur[i98] = mid_b;
                }
            }
            let mid_f = cur[i98].wrapping_add(col_step);
            cur[i98] = mid_f;
            if outer_lo > mid_f || mid_f > outer_hi {
                break;
            }
        }
        if !lots.is_empty() {
            for l in lots.drain(..) {
                h.pz_lock(&l, false);
                h.pz_release(l);
            }
        }
    }
}

impl ParcellizeHost for ZoneDeveloper {
    type Lot = Rc<dyn LotInterface>;
    fn pz_fields(&self) -> ParcellizeFields {
        let region = self.zone_region().as_ref().expect("this+0x138 null (the original crashes)").bounds;
        let bc = [
            self.boundary_conditions()[0],
            self.boundary_conditions()[1],
            self.boundary_conditions()[2],
            self.boundary_conditions()[3],
            self.outer_side(),
            self.inner_side(),
        ];
        ParcellizeFields {
            region,
            lot_size_x: self.lot_size_x(),
            lot_size_z: self.lot_size_z(),
            size_threshold_low: self.size_threshold_low(),
            size_threshold_high: self.size_threshold_high(),
            rows_between_cross_streets: self.rows_between_cross_streets().cast_unsigned(),
            outer_side: self.outer_side().cast_unsigned(),
            inner_side: self.inner_side().cast_unsigned(),
            flags_12c: self.flags_12c() != 0,
            not_highlighting: self.not_highlighting() != 0,
            lay_streets: self.lay_streets() != 0,
            bc,
        }
    }
    fn pz_create_lot_if_possible(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Self::Lot>,
    ) -> bool {
        LotManager::create_lot_if_possible(self, x, z, w, h, facing, lot, false, false, None)
    }
    fn pz_create_lot_remnants(&self, x: i32, z: i32, w: i32, h: i32, facing: i32) {
        self.create_lot_remnants(x, z, w, h, facing);
    }
    fn pz_draw_street(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool) {
        self.draw_street(x1, z1, x2, z2, singles);
    }
    fn pz_cell_count_x(&self) -> i32 {
        self.city.borrow().as_ref().expect("this+0x40 spCity").cell_count_x()
    }
    fn pz_cell_count_z(&self) -> i32 {
        self.city.borrow().as_ref().expect("this+0x40 spCity").cell_count_z()
    }
    fn pz_level(&self, r: &GridRect<i32>) {
        let ld = self.lot_developer.borrow().clone().expect("this+0x90 spLotDeveloper");
        ld.attempt_area_levelling(r, 0.0, true, true, f32::from_bits(ADJUST_RANGE_NONE), None);
    }
    fn pz_lock(&self, lot: &Self::Lot, locked: bool) {
        lot.set_vertices_are_locked(locked);
    }
    fn pz_release(&self, lot: Self::Lot) {
        drop(lot);
    }
}

impl ZoneDeveloper {
    fn zm(&self) -> Rc<dyn ZoneManagerInterface> {
        self.zone_manager.borrow().clone().expect("this+0x70 spZoneManager")
    }

    fn lot_dev(&self) -> Rc<dyn LotDeveloperInterface> {
        self.lot_developer.borrow().clone().expect("this+0x90 spLotDeveloper")
    }

    /// Runs [`parcellize_in`] on this developer.
    pub fn parcellize(&self) {
        parcellize_in(self);
    }

    /// After examining boundaries, parcellizes zone types 1 to 6, uses simple parcellize with 16 for type 7, and with 6 for all other types.
    fn on_zone_parcellize(&self) {
        let zt = self.zone_type();
        if (zt.cast_unsigned()).wrapping_sub(1) < 6 {
            self.parcellize();
        } else if zt == 7 {
            self.simple_parcellize(16);
        } else {
            self.simple_parcellize(6);
        }
    }

    /// A part is parcellized when it contains the highlight point or one of its four neighbours: left when x > 0, right when x is before the last column, up when z > 0, and down when z is below the row count (compared with the count itself, not count minus one).
    /// Both counts are read, in that order, when the point is outside.
    fn on_zone_part_near_point(&self, r: &CellRegion<i32>, p: GridPoint<i32>) -> bool {
        let (px, pz) = (p.x, p.y);
        let at = |i: u32, j: u32| r.width > i && r.height > j && row_bit(r, i, j);
        let j0 = pz.wrapping_sub(r.bounds.y1).cast_unsigned();
        if at(px.wrapping_sub(r.bounds.x1).cast_unsigned(), j0) {
            return true;
        }
        let mut side_hit = false;
        if px > 0 {
            side_hit = at(px.wrapping_sub(1).wrapping_sub(r.bounds.x1).cast_unsigned(), j0);
        }
        let city = self.city.borrow().clone().expect("this+0x40 spCity");
        if px < city.cell_count_x().wrapping_sub(1)
            && at(px.wrapping_add(1).wrapping_sub(r.bounds.x1).cast_unsigned(), j0)
        {
            side_hit = true;
        }
        let mut hit = side_hit;
        let i0 = px.wrapping_sub(r.bounds.x1).cast_unsigned();
        if pz > 0 && at(i0, pz.wrapping_sub(1).wrapping_sub(r.bounds.y1).cast_unsigned()) {
            hit = true;
        }
        if pz < city.cell_count_z() && at(i0, pz.wrapping_add(1).wrapping_sub(r.bounds.y1).cast_unsigned()) {
            return true;
        }
        hit
    }

    /// Without the single-lot flag: the parcellizable region (compressed) gets lot sizes. Streets are extended for types 11, 3, 10, 0 and 6 when the streets flag is set, and jog streets are laid for the same types when the rect spans 2 or more cells each way. The region is then subdivided.
    /// `out` gets a copy of `region`. Each part is parcellized when there is no highlight point or the part touches it; otherwise its cells are cleared from `out`. Then `out` becomes the cells connected to the point (compressed), or nothing, and the zone type is updated when that flag is set.
    /// With the single-lot flag: one lot facing a road (facings and their opposites) is laid, and if that fails `out` is emptied.
    /// `out` is optional and may be absent or hold no region.
    pub fn on_zone(&self, region: &CellRegion<i32>, mut out: Option<&mut Option<CellRegion<i32>>>) {
        if self.single_lot_mode() == 0 {
            self.defer_occupant_operations(true);
            let mut pr = self.create_parcellizable_region(region);
            compress_region(&mut pr);
            let bounds = pr.bounds;
            *self.zone_region_mut() = Some(pr);
            self.determine_lot_size(&bounds);
            if self.lay_streets() != 0 {
                for ty in ON_ZONE_STREET_TYPES {
                    self.extend_as_streets(&bounds, NetworkManager_eNetworkType(ty));
                }
                if bounds.x2.wrapping_sub(bounds.x1) >= 2 && bounds.y2.wrapping_sub(bounds.y1) >= 2 {
                    for ty in ON_ZONE_STREET_TYPES {
                        self.lay_in_jog_streets(&bounds, NetworkManager_eNetworkType(ty));
                    }
                }
            }
            let cur = self.zone_region().clone().expect("this+0x138 null (the original crashes)");
            let mut parts: Vec<CellRegion<i32>> = Vec::new();
            self.subdivide_the_zone(&cur, &mut parts);
            *self.zone_region_mut() = None;
            if let Some(o) = out.as_deref_mut() {
                let mut c = blank_region(region.bounds);
                for i in 0..region.width.cast_signed() {
                    for j in 0..region.height.cast_signed() {
                        let (word, bit) = ((j.cast_unsigned() >> 5) as usize, 1u32 << (j & 31));
                        if row_bit(region, i.cast_unsigned(), j.cast_unsigned()) {
                            c.rows[i.wrap::<usize>()][word] |= bit;
                        } else {
                            c.rows[i.wrap::<usize>()][word] &= !bit;
                        }
                    }
                }
                *o = Some(c);
            }
            for part in parts {
                let near = match self.highlight_point() {
                    None => true,
                    Some(p) => self.on_zone_part_near_point(&part, p),
                };
                if near {
                    *self.zone_region_mut() = Some(part);
                    self.examine_boundaries();
                    self.on_zone_parcellize();
                } else if let Some(o) = out.as_deref_mut() {
                    let o = o.as_mut().expect("*out set above");
                    for i in 0..part.width.cast_signed() {
                        for j in 0..part.height.cast_signed() {
                            if row_bit(&part, i.cast_unsigned(), j.cast_unsigned()) {
                                let rel_x = i.wrapping_add(part.bounds.x1).wrapping_sub(o.bounds.x1);
                                let rel_z = part.bounds.y1.wrapping_sub(o.bounds.y1).wrapping_add(j).cast_unsigned();
                                o.rows[rel_x.wrap::<usize>()][(rel_z >> 5) as usize] &=
                                    (0xffff_fffeu32).rotate_left(rel_z & 31);
                            }
                        }
                    }
                }
                *self.zone_region_mut() = None;
            }
            if let Some(o) = out.as_deref_mut()
                && let Some(p) = self.highlight_point()
            {
                let mut l104 = None;
                let word_idx = o.as_mut().expect("*out set above");
                let row_mask = p.x.wrapping_sub(word_idx.bounds.x1);
                let cleared = p.y.wrapping_sub(word_idx.bounds.y1);
                if row_bit(word_idx, row_mask.cast_unsigned(), cleared.cast_unsigned()) {
                    let mut e = extract_connected_cells(word_idx, row_mask, cleared);
                    compress_region(&mut e);
                    l104 = Some(e);
                }
                *o = l104;
            }
            if self.not_highlighting() != 0 {
                self.update_zone_type(region);
            }
            self.defer_occupant_operations(false);
        } else {
            *self.zone_region_mut() = Some(region.clone());
            self.examine_boundaries();
            *self.zone_region_mut() = None;
            let mut lot = None;
            let (f16c, f168) = (self.inner_side(), self.outer_side());
            let mut facings = vec![f16c, f168, f16c.wrapping_add(2) & 3, f168.wrapping_add(2) & 3];
            let b = region.bounds;
            let ok = self.create_lot_to_face_road(
                b.x1,
                b.y1,
                1i32.wrapping_sub(b.x1).wrapping_add(b.x2),
                1i32.wrapping_sub(b.y1).wrapping_add(b.y2),
                &mut facings,
                &mut lot,
            );
            if let Some(o) = out
                && !ok
            {
                *o = Some(blank_region(b));
            }
        }
    }

    /// Deferred occupant operations. For each cell of `region`, its lot is deleted from the lot map and its remnants recreated when its zone type (held in the zone type field meanwhile) is an RCI zone or 11 or 12.
    /// With `demolish_streets`, cells with a street-like network (0x808) and none of 0x1747 are sent to a region that spDemolition demolishes.
    pub fn on_dezone(&self, region: &CellRegion<i32>, demolish_streets: bool) {
        self.defer_occupant_operations(true);
        let mut l128 = blank_region(region.bounds);
        let mut any = false;
        for (x, z) in region_cells(region) {
            let lot = self.lot_map.borrow()[x.wrap::<usize>()][z.wrap::<usize>()].clone();
            if let Some(lot) = lot {
                let mut r = GridRect::default();
                lot.get_bounding_rect(&mut r);
                let facing = lot.get_facing();
                let zt = lot.get_zone_type();
                self.put_zone_type(zt);
                if self.zm().is_rci_zone(zt) || (zt.cast_unsigned()).wrapping_sub(11) <= 1 {
                    LotManager::delete_lot(self, Some(&lot));
                    self.create_lot_remnants(
                        r.x1,
                        r.y1,
                        1i32.wrapping_sub(r.x1).wrapping_add(r.x2),
                        1i32.wrapping_sub(r.y1).wrapping_add(r.y2),
                        facing,
                    );
                }
                self.put_zone_type(0);
            }
            if !demolish_streets {
                continue;
            }
            if !ZoneDeveloperInterface::exists_network_of_type(self, x, z, DEZONE_NETWORK_MASK) {
                continue;
            }
            if ZoneDeveloperInterface::exists_network_of_type(self, x, z, DEZONE_KEEP_MASK) {
                continue;
            }
            set_region_bit(&mut l128, x, z);
            any = true;
        }
        if any {
            let d = ctx().demolition();
            d.demolish_region(true, &l128, Demolition_PrivilegeType(1), 1, false, None, None, None, None, 0, 0);
        }
        self.defer_occupant_operations(false);
    }

    /// For each cell of `region`, a cell without a lot is collected for the zone manager's `PlaceZone` call with fixed arguments (`&r, 0, 1, 1, 0, 1, 0, 0, 0, 0`).
    /// A lot whose zone type changed gets an empty base texture, unless it is past state 1 and the lot developer does not force empty base textures. That flag is read once.
    pub fn update_zone_type(&self, region: &CellRegion<i32>) {
        let mut l136 = blank_region(region.bounds);
        let ld = self.lot_dev();
        let force = ld.get_force_empty_lot_base_textures();
        let mut any = false;
        for (x, z) in region_cells(region) {
            let Some(lot) = LotManager::get_lot(self, x, z, true) else {
                if LotManager::get_lot(self, x, z, false).is_some() {
                    continue;
                }
                set_region_bit(&mut l136, x, z);
                any = true;
                continue;
            };
            let before = lot.get_zone_type();
            lot.update_zone_type();
            if lot.get_zone_type() == before {
                continue;
            }
            if !force && lot.get_state().0.cast_signed() > 1 {
                continue;
            }
            ld.set_empty_lot_base_texture(Some(&lot));
        }
        if any {
            self.zm().place_zone(&mut l136, 0, true, true, false, true, false, None, None, None);
        }
    }

    /// See [`boundary_lot_texture_in`].
    pub fn get_boundary_lot_texture(&self, bt: &[i32; 4]) -> (u32, u8, bool) {
        boundary_lot_texture_in(
            &self.boundary_rules(),
            bt,
            (self.fallback_texture(), self.fallback_rotation(), self.fallback_flip() != 0),
        )
    }

    fn mark_highlight(&self, view: &dyn TerrainViewInterface, x: i32, z: i32, bt: &[i32; 4], color: i32) {
        let (tex, rot, flip) = self.get_boundary_lot_texture(bt);
        let key = PersistResourceKey {
            type_id: HIGHLIGHT_TEXTURE_TYPE,
            group_id: HIGHLIGHT_TEXTURE_GROUP,
            instance_id: tex.wrapping_add(self.draw_context_value().cast_unsigned()),
        };
        view.mark_selected_textured_point_combiner(
            &GridPoint { x, y: z },
            &key,
            rot,
            flip,
            color.cast_unsigned(),
            GDCombinerOp(3),
            false,
        );
    }

    /// Clears the highlight map, then for each cell of `region` with no network of 0x1f4f, a lot of another zone type and no existing entry, marks the boundary texture on the terrain view in the zone's drag colour (combiner mode 3).
    /// The four sides: 0 when the neighbour belongs to the same parcel, 2 on the facing side, otherwise 1. All sides are 0 for zone types 7 to 9.
    pub fn update_highlight_textures(&self, region: &CellRegion<i32>) {
        let zt = self.zone_type();
        let color = self.zm().get_zone_drag_color(zt);
        let type_group = (zt.cast_unsigned()).wrapping_sub(7);
        let view = self.terrain_view.borrow().clone().expect("this+0x60 TerrainView");
        let cells = self.cells_178().clone();
        for (&(kx, kz), &(p, n)) in &cells {
            let mut bt = [0i32; 4];
            if type_group >= 3 {
                bt = [1, 1, 1, 1];
                for (slot, dx, dz) in [(0usize, 0i32, -1i32), (2, 0, 1), (3, -1, 0), (1, 1, 0)] {
                    let k = (kx.wrapping_add(dx), kz.wrapping_add(dz));
                    if cells.get(&k).is_some_and(|q| q.0 == p) {
                        bt[slot] = 0;
                    } else if n == slot.trunc::<i32>() {
                        bt[slot] = 2;
                    }
                }
            }
            self.mark_highlight(&*view, kx, kz, &bt, color);
        }
        for (x, z) in region_cells(region) {
            if ZoneDeveloperInterface::exists_network_of_type(self, x, z, HIGHLIGHT_NETWORK_MASK) {
                continue;
            }
            let Some(lot) = LotManager::get_lot(self, x, z, false) else {
                continue;
            };
            if lot.get_zone_type().cast_unsigned() == zt.cast_unsigned() {
                continue;
            }
            if cells.contains_key(&(x, z)) {
                continue;
            }
            let mut bt = [0i32; 4];
            if type_group >= 3 {
                bt = [1, 1, 1, 1];
                for (slot, dx, dz) in [(0usize, 0i32, -1i32), (2, 0, 1), (3, -1, 0), (1, 1, 0)] {
                    let n = LotManager::get_lot(self, x.wrapping_add(dx), z.wrapping_add(dz), false);
                    if n.is_some_and(|n| same_lot(&n, &lot)) {
                        bt[slot] = 0;
                    } else if lot.get_facing() == slot.trunc::<i32>() {
                        bt[slot] = 2;
                    }
                }
            }
            self.mark_highlight(&*view, x, z, &bt, color);
        }
    }

    /// With the highlight-active flag cleared, using the zone type and highlight point: an RCI zone type clears the highlight, runs `on_zone` into `out` and updates the textures. Then the flag is set to 1 and the other state is reset to 0.
    pub fn highlight_parcels_impl(
        &self,
        region: &CellRegion<i32>,
        zt: ZoneManager_ZoneType,
        point: Option<&GridPoint<i32>>,
        out: Option<&mut Option<CellRegion<i32>>>,
    ) {
        self.put_not_highlighting(0);
        self.put_zone_type(zt.0.cast_signed());
        self.put_highlight_point(point.copied());
        if self.zm().is_rci_zone(zt.0.cast_signed()) {
            self.clear_highlight();
            self.on_zone(region, out);
            self.update_highlight_textures(region);
        }
        self.put_not_highlighting(1);
        self.put_zone_type(0);
        self.put_highlight_point(None);
    }

    /// Uses the given zone type while it runs. An RCI type clears the highlight and zones with no output region; any other type dezones.
    pub fn do_parcellization_impl(&self, region: &CellRegion<i32>, zt: ZoneManager_ZoneType, demolish_streets: bool) {
        self.put_zone_type(zt.0.cast_signed());
        if self.zm().is_rci_zone(zt.0.cast_signed()) {
            self.clear_highlight();
            self.on_zone(region, None);
        } else {
            self.on_dezone(region, demolish_streets);
        }
        self.put_zone_type(0);
    }

    /// Reports whether a network of the given type exists at the cell. The network lookup is checked first. Outside highlighting mode, the street tool's occupant check (`OccupantExists(x, z, 8)`) is used for masks containing 8, or the dirt-road tool's check (0x800) for masks containing 0x800, and its result is returned.
    pub fn exists_network_of_type_impl(&self, x: i32, z: i32, mask: u32) -> bool {
        if self.get_network(x, z, mask).is_some() {
            return true;
        }
        if self.not_highlighting() != 0 {
            return false;
        }
        let mut l44 = 0u32;
        if mask & 8 != 0 {
            let t = self.street_tool.borrow().clone().expect("this+0x80 street tool");
            return t.occupant_exists(x, z, 8, &mut l44);
        }
        if (mask >> 8) & 8 == 0 {
            return false;
        }
        let t = self.dirt_road_tool.borrow().clone().expect("this+0x78 dirt road tool");
        t.occupant_exists(x, z, 0x800, &mut l44)
    }

    /// Deletes a lot. While highlighting, it only records each cell of the lot as (the lot's first cell, its facing).
    /// Otherwise it removes the building's zot prop via the lot developer, removes the base texture occupant from the occupant manager, removes the lot from the map and list, releases its business unit (if any), then shuts the lot down and releases it.
    pub fn delete_lot_impl(&self, lot: &Rc<dyn LotInterface>) {
        let mut r = GridRect::default();
        lot.get_bounding_rect(&mut r);
        let (x1, z1) = (r.x1, r.y1);
        let xm = if r.x1 > r.x2 { r.x1 } else { r.x2 };
        let zm = if r.y2 < r.y1 { r.y1 } else { r.y2 };
        let cells = || {
            let mut v = Vec::new();
            let mut z = z1;
            loop {
                let mut x = x1;
                loop {
                    v.push((x, z));
                    x = x.wrapping_add(1);
                    if x > xm {
                        break;
                    }
                }
                z = z.wrapping_add(1);
                if z > zm {
                    break;
                }
            }
            v
        };
        if self.not_highlighting() == 0 {
            let facing = lot.get_facing();
            let mut m = self.cells_190_mut();
            for c in cells() {
                m.insert(c, (GridPoint { x: x1, y: z1 }, facing));
            }
            return;
        }
        // This exists only in Avenue: the object mods learn that the building on the lot, then the lot, are gone.
        crate::lot_developer::report_building_removed(&**lot);
        crate::lot_developer::report_object(avenue_mod_api::ChangeKind::Removed, &**lot, None);
        self.lot_dev().remove_building_zot_prop(Some(lot));
        let bds = self.building_development_sim.borrow().clone().expect("this+0x38 spBuildingDevelopmentSim");
        let mut tex: Option<Rc<dyn LotBaseTextureOccupantInterface>> = None;
        let ld = bds.get_lot_developer().expect("GetLotDeveloper");
        if ld.get_lot_base_texture_occupant(Some(lot), &mut tex, false) {
            let t = tex.take().expect("GetLotBaseTextureOccupant true without an occupant");
            let om = self.occupant_manager.borrow().clone().expect("this+0x50 spOccupantManager");
            om.remove_occupant(t.as_occupant().as_ref(), true, 0);
        }
        {
            let mut map = self.lot_map.borrow_mut();
            for (x, z) in cells() {
                map[x.wrap::<usize>()][z.wrap::<usize>()] = None;
            }
        }
        self.lots.remove(&ByAddress(lot.clone()));
        if lot.get_unit().is_some() {
            bds.get_lot_developer().expect("GetLotDeveloper").remove_lot_from_its_business_unit(Some(lot));
        }
        lot.shutdown();
        // Releases the lot manager's reference, which was taken when the lot was created.
        framework::refcount::release(&**lot);
    }

    /// Collects the lots in the cell rect (not exact) and deletes each one. The collection starts empty, so the count returned is its length.
    pub fn delete_lots_impl(&self, x1: i32, z1: i32, x2: i32, z2: i32) {
        let mut v = Vec::new();
        LotManager::get_lots_in_cell_rect(self, &mut v, x1, z1, x2, z2, false);
        if !v.is_empty() {
            for l in &v {
                LotManager::delete_lot(self, Some(l));
            }
        }
    }

    /// Computed by [`lot_vertex_adjustment_range_in`] over the lot map.
    pub fn get_lot_vertex_altitude_adjustment_range_impl(&self, x: i32, z: i32) -> (f32, f32) {
        let map = self.lot_map.borrow();
        lot_vertex_adjustment_range_in(
            (self.city_cells_x(), self.city_cells_z()),
            x,
            z,
            &|i, j| map[i.wrap::<usize>()][j.wrap::<usize>()].clone(),
            &|a, b| same_lot(a, b),
            &|l| l.get_state().0.cast_signed(),
        )
    }

    /// Picks a random lot: up to 999 attempts, each drawing x then z uniformly within the city size, until a cell with a lot is found.
    pub fn get_random_lot_impl(&self) -> Option<Rc<dyn LotInterface>> {
        let (cx, cz) = (self.city_cells_x().cast_unsigned(), self.city_cells_z().cast_unsigned());
        for _ in 0..999 {
            let (x, z) = {
                let mut r = RANDOM.lock().unwrap();
                let x = r.random_uint32_uniform(cx);
                (x, r.random_uint32_uniform(cz))
            };
            if let Some(l) = &self.lot_map.borrow()[x as usize][z as usize] {
                return Some(l.clone());
            }
        }
        None
    }

    /// Returns the lot at the occupant's cell: a non-exact lookup at the cell computed from the occupant's x and z via [`occupant_cell_coord`].
    pub fn get_occupant_lot_impl(&self, occupant: &dyn OccupantInterface) -> Option<Rc<dyn LotInterface>> {
        let mut pos = [0f32; 3];
        occupant.get_position(&mut pos);
        let x = occupant_cell_coord(pos[0]);
        let z = occupant_cell_coord(pos[2]);
        LotManager::get_lot(self, x, z, false)
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-04e: the lot map queries, the lot-savvy altitudes, CanCreateLot/CreateLot and the
// serialization, CanCreatePloppedLot with CheckLotTerrainConstraints and the anonymous
// DecodeNetworkConnectionObject (these three read from the machine code).

/// The class identifier of the zone developer.
pub const CLSID_ZONE_DEVELOPER: u32 = 0x498f_9b01;

/// Hashes a lot pointer by its address shifted right by 2. Sets using it are only probed, never iterated.
pub struct LotPointerHash;

impl framework::libcxx::LibcxxHash<ByAddress<Rc<dyn LotInterface>>> for LotPointerHash {
    fn hash(key: &ByAddress<Rc<dyn LotInterface>>) -> usize {
        (Rc::as_ptr(&key.0).cast::<u8>() as usize) >> 2
    }
}

/// Writes the vertex segment for the edge. The first set bit of `side` among 1 (row z1), 2 (column x2+1), 4 (row z2+1) and 8 (column x1) selects it. If none is set, `out` is left untouched.
pub fn get_vertices_at_edge_of_lot_in(r: &GridRect<i32>, side: i32, out: &mut GridRect<i32>) {
    let (x1, y1, x2, y2) = if side & 1 != 0 {
        (r.x1, r.y1, r.x2.wrapping_add(1), r.y1)
    } else if side & 2 != 0 {
        let x = r.x2.wrapping_add(1);
        (x, r.y1, x, r.y2.wrapping_add(1))
    } else if side & 4 != 0 {
        let z = r.y2.wrapping_add(1);
        (r.x1, z, r.x2.wrapping_add(1), z)
    } else if side & 8 != 0 {
        (r.x1, r.y1, r.x1, r.y2.wrapping_add(1))
    } else {
        return;
    };
    out.x1 = x1;
    out.y1 = y1;
    out.x2 = x2;
    out.y2 = y2;
}

/// `out` starts as (0, 0, -1, -1). The first set bit of `side` (1 north, 2 east, 4 south, 8 west) picks the row or column of cells just outside the rect, when those cells are inside the city (`cells_x` and `cells_z` give the city size). Returns whether `out.x2 >= out.x1`.
pub fn get_neighbor_cells_at_edge_of_lot_in(
    cells_x: i32,
    cells_z: i32,
    r: &GridRect<i32>,
    side: i32,
    out: &mut GridRect<i32>,
) -> bool {
    *out = GridRect { x1: 0, y1: 0, x2: -1, y2: -1 };
    if side & 1 != 0 {
        if r.y1 <= 0 {
            return out.x2 >= 0;
        }
        let z = r.y1 - 1;
        *out = GridRect { x1: r.x1, y1: z, x2: r.x2, y2: z };
        return out.x2 >= r.x1;
    }
    if side & 2 != 0 {
        if r.x2 >= cells_x.wrapping_sub(1) {
            return out.x2 >= 0;
        }
        let x = r.x2 + 1;
        *out = GridRect { x1: x, y1: r.y1, x2: x, y2: r.y2 };
        return out.x2 >= x;
    }
    if side & 4 != 0 {
        if r.y2 >= cells_z.wrapping_sub(1) {
            return out.x2 >= 0;
        }
        let z = r.y2 + 1;
        *out = GridRect { x1: r.x1, y1: z, x2: r.x2, y2: z };
        return out.x2 >= r.x1;
    }
    if side & 8 == 0 || r.x1 <= 0 {
        return out.x2 >= 0;
    }
    let x = r.x1 - 1;
    *out = GridRect { x1: x, y1: r.y1, x2: x, y2: r.y2 };
    out.x2 >= x
}

/// Maps a coordinate to a cell index: `v * 0.0625 - 0.499`, rounded by adding 12582912.0 (0x4b400000 as a float) and reading the low mantissa bits. This avoids a float-to-int conversion.
pub fn lot_savvy_cell_of(v: f32) -> i32 {
    let f = v * 0.0625f32 + -0.499f32 + 12_582_912.0f32;
    (f.to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
}

/// Direction k (0..3) of a connection's edge mask is the neighbor at (x + `K_NEXT_Z`[k + 1], z + `K_NEXT_Z`[k]): x-1, z-1, x+1, z+1. The table is indexed from -1, so k + 1 and k both fall inside it.
const K_NEXT_Z: [i32; 5] = [0, -1, 0, 1, 0];

/// Looks up the flag for a network type without a bounds check. Types 13..15 fall in zero padding and give 0. Any type past 15 also gives 0, since no network type is that large.
fn flag_for_network_type(t: u32) -> u32 {
    K_FLAG_FOR_NETWORK_TYPE.get(t as usize).copied().unwrap_or(0)
}

/// Expands the low bit of each byte to a full 0x0f mask: ((v + 0x0f0f0f0f) >> 4 & 0x01010101) * 15, computed in 32 bits.
fn edge_byte_mask(v: u32) -> u32 {
    ((v.wrapping_add(0x0f0f_0f0f) >> 4) & 0x0101_0101).wrapping_mul(15)
}

/// What (anonymous `namespace)::DecodeNetworkConnectionObject` writes through its out parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkConnectionDecode {
    /// int& (r8): the connection's cell x.
    pub x: i32,
    /// int& (r9): the connection's cell z.
    pub z: i32,
    /// unsigned int& (7th): ids[1], rotated.
    pub edges_a: u32,
    /// unsigned int& (8th): ids[2], rotated.
    pub edges_b: u32,
    /// Network type, taken from the first id of the connection object.
    pub network_type: u32,
}

/// Decodes a network connection object. The configuration's size is read, and the object's position is converted to a cell at the centre of its footprint (cx, cz). The rect's origin is added to the rotated cell: rotation 0 gives (w-1-cx, h-1-cz), 1 gives (cz, w-1-cx), 3 gives (h-1-cz, cx), and any other rotation gives (cx, cz).
/// ids[0] is the network type. ids[1] and ids[2] have no bounds check and are rotated left by ((f2 + rotation) % 4) * 8 bits, with the shift count taken mod 32.
pub fn decode_network_connection_object(
    cfg: &dyn LotConfigurationInterface,
    obj: &::av_networks::lot_configuration::LotConfigurationObject,
    rect: &GridRect<i32>,
    rotation: i32,
) -> NetworkConnectionDecode {
    let (mut w, mut h) = (0u32, 0u32);
    cfg.get_size(&mut w, &mut h);
    let city = ctx().city();
    let (mut cx, mut cz) = (0i32, 0i32);
    city.position_to_cell(
        f32::midpoint(obj.rect_18, obj.rect_10),
        f32::midpoint(obj.rect_1c, obj.rect_14),
        &mut cx,
        &mut cz,
    );
    let w1 = (w.cast_signed()).wrapping_sub(1);
    let h1 = (h.cast_signed()).wrapping_sub(1);
    let (dx, dz) = match rotation {
        3 => (h1.wrapping_sub(cz), cx),
        1 => (cz, w1.wrapping_sub(cx)),
        0 => (w1.wrapping_sub(cx), h1.wrapping_sub(cz)),
        _ => (cx, cz),
    };
    let n = i32::from(obj.byte_2).wrapping_add(rotation);
    let count = (((n % 4) * 8).cast_unsigned()) & 31;
    NetworkConnectionDecode {
        x: dx.wrapping_add(rect.x1),
        z: dz.wrapping_add(rect.y1),
        edges_a: obj.ids[1].rotate_left(count),
        edges_b: obj.ids[2].rotate_left(count),
        network_type: obj.ids[0],
    }
}

/// Computes the cell rect of a lot configuration object. Its corner positions are converted to cells a, b (the minimum corner plus 8) and c, d (the maximum corner plus 8, minus 1). These are then mapped by rotation: 0 gives (w-1-c, w-1-a, h-1-d, h-1-b), 1 gives (b, d, w-1-c, w-1-a), 2 gives (a, c, b, d), 3 gives (h-1-d, h-1-b, a, c). Rotations above 3 give None, since the rotation is unsigned.
fn terrain_constraint_cells(
    city: &dyn CityInterface,
    obj: &::av_networks::lot_configuration::LotConfigurationObject,
    rotation: i32,
    w1: i32,
    h1: i32,
) -> Option<(i32, i32, i32, i32)> {
    let (mut a, mut b) = (0i32, 0i32);
    city.position_to_cell(obj.rect_18 + 8.0f32, obj.rect_1c + 8.0f32, &mut a, &mut b);
    let (mut c, mut d) = (0i32, 0i32);
    city.position_to_cell(obj.rect_10 + 8.0f32, obj.rect_14 + 8.0f32, &mut c, &mut d);
    let c = c.wrapping_sub(1);
    let d = d.wrapping_sub(1);
    match rotation {
        0 => Some((w1.wrapping_sub(c), w1.wrapping_sub(a), h1.wrapping_sub(d), h1.wrapping_sub(b))),
        1 => Some((b, d, w1.wrapping_sub(c), w1.wrapping_sub(a))),
        2 => Some((a, c, b, d)),
        3 => Some((h1.wrapping_sub(d), h1.wrapping_sub(b), a, c)),
        _ => None,
    }
}

/// Inserts a value after the iterator's current node. At the end position the value goes to the back. Otherwise it goes right after the current node, and the iterator steps back to the previous node (or to the end position if the current node was the first). The list size and the zone developer's lot count then go up.
/// The list is passed in explicitly, because this iterator has no owner pointer. `CreateLot` passes the list that `GetSafeLotIterator` returns.
fn safe_list_add_after(
    list: &SafeList<ByAddress<Rc<dyn LotInterface>>>,
    it: &crate::safe_list::SafeListIterator,
    v: ByAddress<Rc<dyn LotInterface>>,
) {
    list.push_back_node(v);
    if let Some(cur) = it.current.get() {
        let mut items = list.items.borrow_mut();
        if let Some(pos) = items.iter().position(|(i, _)| *i == cur) {
            let node = items.pop().expect("the node push_back_node added");
            items.insert(pos + 1, node);
            it.current.set(if pos == 0 { None } else { Some(items[pos - 1].0) });
        }
    }
    list.count.set(list.count.get().wrapping_add(1));
}

impl ZoneDeveloper {
    /// `lot_map[x][z]`. The original indexes the vectors without checking their sizes.
    fn lot_at(&self, x: i32, z: i32) -> Option<Rc<dyn LotInterface>> {
        self.lot_map.borrow()[x.wrap::<usize>()][z.wrap::<usize>()].clone()
    }

    fn terrain_rc(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("this+0x58 spTerrain")
    }

    /// Returns the lot at (x, z). Returns none outside the city bounds [0, `cells_x`) x [0, `cells_z`). With `exact`, returns none unless the lot's location is this very cell.
    pub fn get_lot_impl(&self, x: i32, z: i32, exact: bool) -> Option<Rc<dyn LotInterface>> {
        if x < 0 || z < 0 || self.city_cells_x() <= x || self.city_cells_z() <= z {
            return None;
        }
        let lot = self.lot_at(x, z);
        if exact {
            let l = lot.as_ref()?;
            let (mut lx, mut lz) = (0, 0);
            l.get_location(&mut lx, &mut lz);
            if lx != x || lz != z {
                return None;
            }
        }
        lot
    }

    /// Returns the lot at a world position. If the position is inside the city, it is converted to a cell and looked up there (non-exact).
    pub fn get_lot_by_position_impl(&self, p: &Vector3) -> Option<Rc<dyn LotInterface>> {
        let city = self.city.borrow().clone().expect("this+0x40 spCity");
        if !city.location_is_in_bounds(p.x, p.z) {
            return None;
        }
        let (mut x, mut z) = (0, 0);
        city.position_to_cell(p.x, p.z, &mut x, &mut z);
        LotManager::get_lot(self, x, z, false)
    }

    /// Clears the list and fills it with the lots in the cell rect, clamping the corners to the city. An empty rect yields 0.
    /// Non-exact: scans column by column (x outer, z inner), adding a lot unless it is the same as the cell above (z-1, same column) or the previous column's lot at the same z.
    /// Exact: scans row by row (z outer, x inner), adding only cells whose lot's location is that cell. Returns the number added.
    pub fn get_lots_in_cell_rect_impl(
        &self,
        out: &mut Vec<Rc<dyn LotInterface>>,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        exact: bool,
    ) -> i32 {
        out.clear();
        let x1 = if x1 < 0 { 0 } else { x1 };
        let z1 = if z1 < 0 { 0 } else { z1 };
        let (cx, cz) = (self.city_cells_x(), self.city_cells_z());
        let x2 = if cx > x2 { x2 } else { cx.wrapping_sub(1) };
        let z2 = if cz > z2 { z2 } else { cz.wrapping_sub(1) };
        if x1 > x2 || z1 > z2 {
            return 0;
        }
        let mut count = 0;
        if !exact {
            let map = self.lot_map.borrow();
            let mut prev_col: Option<&Vec<Option<Rc<dyn LotInterface>>>> = None;
            let mut x = x1;
            loop {
                let col = &map[x.wrap::<usize>()];
                let mut above: Option<&Rc<dyn LotInterface>> = None;
                for z in z1..=z2 {
                    let cur = col[z.wrap::<usize>()].as_ref();
                    if let Some(l) = cur {
                        let same_above = above.is_some_and(|a| same_lot(a, l));
                        let same_left =
                            prev_col.is_some_and(|p| p[z.wrap::<usize>()].as_ref().is_some_and(|a| same_lot(a, l)));
                        if !same_above && !same_left {
                            out.push(l.clone());
                            count += 1;
                        }
                    }
                    above = cur;
                }
                prev_col = Some(col);
                if x >= x2 {
                    return count;
                }
                x += 1;
            }
        }
        for z in z1..=z2 {
            for x in x1..=x2 {
                let Some(l) = self.lot_at(x, z) else { continue };
                let (mut lx, mut lz) = (0, 0);
                l.get_location(&mut lx, &mut lz);
                if lx == x && lz == z {
                    out.push(l);
                    count += 1;
                }
            }
        }
        count
    }

    /// Collects lots on the ring of cells around the rect: the full top and bottom rows (x1-1..x2+1 on rows z1-1 and z2+1), and only the left and right columns (x1-1 and x2+1) in between. Cells outside the city are skipped, and a side outside the city clears its bit in `sides` (8 west, 1 north, 2 east, 4 south).
    /// A cell's lot counts when its bounding rect does not touch the rect, the cell is not on a side whose bit is clear (unless `sides` is exactly 15), and the lot is not already in the list. The list is not cleared first. Returns the number appended.
    pub fn get_lots_surrounding_rect_impl(
        &self,
        r: &GridRect<i32>,
        out: &mut Vec<Rc<dyn LotInterface>>,
        sides: i32,
    ) -> i32 {
        let (x0, z0) = (r.x1.wrapping_sub(1), r.y1.wrapping_sub(1));
        let (x3, z3) = (r.x2.wrapping_add(1), r.y2.wrapping_add(1));
        let (min_x, s1) = if r.x1 <= 0 { (0, sides & !8) } else { (x0, sides) };
        let (min_z, s2) = if r.y1 <= 0 { (0, s1 & !1) } else { (z0, s1) };
        let cx = self.city_cells_x();
        let (max_x, s3) = if x3 < cx { (x3, s2) } else { (cx.wrapping_sub(1), s2 & !2) };
        let cz = self.city_cells_z();
        let (s4, max_z) = if z3 < cz { (s3, z3) } else { (s3 & !4, cz.wrapping_sub(1)) };
        let end_x = if x0 > x3 { x0 } else { x3 };
        let end_z = if z3 < z0 { z0 } else { z3 };
        let span = end_x.wrapping_sub(x0);
        let (mut x, mut z, mut step) = (x0, z0, 1i32);
        let mut count = 0;
        let mut first = true;
        loop {
            if !first {
                x = x.wrapping_add(step);
                if x > end_x {
                    if z >= end_z {
                        return count;
                    }
                    z += 1;
                    let mid = if span > 0 { span } else { 1 };
                    step = if z >= end_z { 1 } else { mid };
                    x = x0;
                }
            }
            first = false;
            if max_z < z || max_x < x || min_z > z || min_x > x {
                continue;
            }
            let Some(lot) = self.lot_at(x, z) else { continue };
            let mut b = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut b);
            if !(b.x2 < r.x1 || b.x1 > r.x2 || b.y2 < r.y1 || b.y1 > r.y2) {
                continue;
            }
            let off_side = ((z ^ z0) | (s4 & 1)) == 0
                || ((x ^ x3) | (s4 & 2)) == 0
                || ((z ^ z3) | (s4 & 4)) == 0
                || ((x ^ x0) | (s4 & 8)) == 0;
            if s4 != 15 && off_side {
                continue;
            }
            if !out.iter().any(|l| same_lot(l, &lot)) {
                out.push(lot);
                count += 1;
            }
        }
    }

    /// Finds lots around the given lot by taking its bounding rect and delegating to the rect version. Returns that count.
    pub fn get_lots_surrounding_lot_impl(
        &self,
        lot: &dyn LotInterface,
        out: &mut Vec<Rc<dyn LotInterface>>,
        sides: i32,
    ) -> i32 {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        self.get_lots_surrounding_rect_impl(&r, out, sides)
    }

    /// Looks up the non-exact lot at (x, z). If there is none, returns 0. Otherwise returns the surrounding-lots search for that lot.
    pub fn get_lots_surrounding_lot_at_cell_impl(
        &self,
        x: i32,
        z: i32,
        out: &mut Vec<Rc<dyn LotInterface>>,
        sides: i32,
    ) -> i32 {
        match self.get_lot_impl(x, z, false) {
            None => 0,
            Some(lot) => self.get_lots_surrounding_lot_impl(&*lot, out, sides),
        }
    }

    /// Sets found to true up front. Checks the four cells around the vertex in order (x-1, z-1), (x, z-1), (x-1, z), (x, z), each only if it is inside the city. The first lot that is not `exclude` and has flag bit 1 gives its altitude.
    /// If none qualifies, found is set to false and the terrain's altitude at the vertex is returned.
    pub fn get_lot_savvy_terrain_vertex_altitude_impl(
        &self,
        x: i32,
        z: i32,
        exclude: Option<&Rc<dyn LotInterface>>,
        mut found: Option<&mut bool>,
    ) -> f32 {
        if let Some(f) = found.as_deref_mut() {
            *f = true;
        }
        let (cx, cz) = (self.city_cells_x(), self.city_cells_z());
        let (xm, zm) = (x.wrapping_sub(1), z.wrapping_sub(1));
        let cells =
            [(x > 0 && z > 0, xm, zm), (z > 0 && cx > x, x, zm), (x > 0 && cz > z, xm, z), (cx > x && cz > z, x, z)];
        for (inside, lx, lz) in cells {
            if !inside {
                continue;
            }
            if let Some(l) = self.lot_at(lx, lz)
                && !exclude.is_some_and(|e| same_lot(e, &l))
                && (l.get_flags() & 1) != 0
            {
                return l.get_altitude();
            }
        }
        if let Some(f) = found {
            *f = false;
        }
        self.terrain_rc().get_altitude_at_vertex(x, z)
    }

    /// Converts each coordinate to a cell with [`lot_savvy_cell_of`]. A cell outside [0, count) is clamped into that range. A lot there with flag bit 1 gives found = true and its altitude.
    /// Otherwise found = false and the terrain altitude at the original coordinates is returned.
    pub fn get_lot_savvy_terrain_altitude_impl(&self, fx: f32, fz: f32, found: Option<&mut bool>) -> f32 {
        let mut x = lot_savvy_cell_of(fx);
        let mut z = lot_savvy_cell_of(fz);
        let cx = self.city_cells_x();
        if x.cast_unsigned() >= cx.cast_unsigned() {
            let c = if x > 0 { x } else { 0 };
            x = if c < cx { c } else { cx.wrapping_sub(1) };
        }
        let cz = self.city_cells_z();
        if z.cast_unsigned() >= cz.cast_unsigned() {
            let c = if z > 0 { z } else { 0 };
            z = if c < cz { c } else { cz.wrapping_sub(1) };
        }
        if let Some(l) = self.lot_at(x, z)
            && (l.get_flags() & 1) != 0
        {
            if let Some(f) = found {
                *f = true;
            }
            return l.get_altitude();
        }
        if let Some(f) = found {
            *f = false;
        }
        self.terrain_rc().get_altitude(fx, fz)
    }

    /// Returns the altitude of the lot at the cell, with no bounds check, if that lot has flag bit 1. Then found is set to true.
    /// Otherwise found is set to false and the terrain altitude at the cell's centre, (x + 0.5) * 16, is returned.
    pub fn get_lot_savvy_cell_altitude_impl(&self, x: i32, z: i32, found: Option<&mut bool>) -> f32 {
        if let Some(l) = self.lot_at(x, z)
            && (l.get_flags() & 1) != 0
        {
            if let Some(f) = found {
                *f = true;
            }
            return l.get_altitude();
        }
        if let Some(f) = found {
            *f = false;
        }
        self.terrain_rc().get_altitude((x.to_f32_lossy() + 0.5f32) * 16.0f32, (z.to_f32_lossy() + 0.5f32) * 16.0f32)
    }

    /// Water check: allowed if `ignore_water` is set or the configuration is compatible with water. With no configuration, it is false.
    /// A width <= 0 gives 8. Otherwise the result is the minimum of the per-cell check over the w by h cells starting at (x, z), starting from 8.
    pub fn can_create_lot_impl(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        ignore_zone: bool,
        ignore_water: bool,
        cfg: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        let water = if ignore_water { true } else { cfg.is_some_and(|c| c.is_compatible_with_water()) };
        if w <= 0 {
            return 8;
        }
        let end_x = w.wrapping_add(x);
        let mut best = 8;
        let mut xi = x;
        loop {
            let mut zi = z;
            while zi < h.wrapping_add(z) {
                let r = self.can_create_lot_on_cell(xi, zi, ignore_zone, water);
                if r < best {
                    best = r;
                }
                zi += 1;
            }
            xi += 1;
            if xi >= end_x {
                return best;
            }
        }
    }

    /// Checks the lot's terrain constraints. Only the rect's corner (x1, y1) is used. The configuration's objects and size are read. With no objects, the result is 8.
    /// For each object, using its cell rect offset by (x1, y1): a type 6 object on any water cell sets the water flag and stops scanning that row. A type 5 object on a cell that fails the terrain check sets the terrain flag, with the same row stop. If ids[0] == 1 (no ids counts as 0), the two-cell strip on side (f2 + rotation + 2) % 4 must be in bounds and navigable on every cell. The sides are 0 above, 1 right, 2 below, 3 left, and a negative value means the rect itself.
    /// Returns 6 with the water flag, else 5 with the terrain flag, else 8. For rotations above 3, values start from 0 rather than uninitialised state.
    pub fn check_lot_terrain_constraints(
        &self,
        rect: GridRect<i32>,
        rotation: i32,
        cfg: &dyn LotConfigurationInterface,
    ) -> i32 {
        let objs = cfg.get_lot_configuration_object_array();
        let (mut w, mut h) = (0u32, 0u32);
        cfg.get_size(&mut w, &mut h);
        if objs.is_empty() {
            return 8;
        }
        let (rx, ry) = (rect.x1, rect.y1);
        let w1 = (w.cast_signed()).wrapping_sub(1);
        let h1 = (h.cast_signed()).wrapping_sub(1);
        let mut water = false; // -0xd0
        let mut terrain_flag = false; // -0x2c
        let mut r6 = (0i32, 0i32, 0i32, 0i32); // -0x78, -0x44, -0x54, -0x30
        let mut r5 = (0i32, 0i32, 0i32, rx); // -0x50, -0x68, r15d, r13d
        for o in objs.iter() {
            let obj = o;
            if obj.kind == 6 {
                let city = self.city.borrow().clone().expect("this+0x40 (a null call in the original)");
                if let Some(r) = terrain_constraint_cells(&*city, obj, rotation, w1, h1) {
                    r6 = r;
                }
                r6 = (r6.0.wrapping_add(rx), r6.1.wrapping_add(rx), r6.2.wrapping_add(ry), r6.3.wrapping_add(ry));
                let (xs, xe, zs, ze) = r6;
                if zs <= ze {
                    for z in zs..=ze {
                        if xs <= xe && (xs..=xe).any(|x| ZoneDeveloperInterface::is_cell_water(self, x, z)) {
                            water = true;
                        }
                    }
                }
            } else if obj.kind == 5 {
                let first_id = obj.ids.first().copied().unwrap_or(0);
                let city = self.city.borrow().clone().expect("this+0x40 (a null call in the original)");
                if let Some(r) = terrain_constraint_cells(&*city, obj, rotation, w1, h1) {
                    r5 = r;
                }
                r5 = (r5.0.wrapping_add(rx), r5.1.wrapping_add(rx), r5.2.wrapping_add(ry), r5.3.wrapping_add(ry));
                let (xs, xe, zs, ze) = r5;
                let mut f = terrain_flag;
                if zs <= ze {
                    let terrain = self.terrain_rc();
                    for z in zs..=ze {
                        if xs <= xe {
                            let failed = (xs..=xe).any(|x| {
                                !terrain.cell_has_water(x.cast_unsigned(), z.cast_unsigned())
                                    || terrain.cell_has_land(x.cast_unsigned(), z.cast_unsigned())
                            });
                            if failed {
                                f = true;
                            }
                        }
                    }
                }
                if first_id == 1 {
                    let side = i32::from(obj.byte_2).wrapping_add(rotation.wrapping_add(2)) % 4;
                    // (x from, x to, z from, z to, whether z from <= z to is checked first)
                    let (xa, xb, za, zb, check) = match side {
                        0 => (xs, xe, zs.wrapping_sub(2), zs.wrapping_sub(1), false),
                        1 => (xe.wrapping_add(1), xe.wrapping_add(2), zs, ze, true),
                        2 => (xs, xe, ze.wrapping_add(1), ze.wrapping_add(2), false),
                        3 => (xs.wrapping_sub(2), xs.wrapping_sub(1), zs, ze, true),
                        _ => (xs, xe, zs, ze, true),
                    };
                    if !check || za <= zb {
                        let mut z = za;
                        loop {
                            if xa <= xb {
                                let city = self.city.borrow().clone().expect("this+0x40 (a null call in the original)");
                                let sw = ctx().surface_water();
                                for x in xa..=xb {
                                    if !city.cell_is_in_bounds(x, z) || !sw.is_navigable(x, z, 0, None) {
                                        f = true;
                                        break;
                                    }
                                }
                            }
                            if z >= zb {
                                break;
                            }
                            z = z.wrapping_add(1);
                        }
                    }
                }
                terrain_flag = f;
            }
        }
        if water {
            6
        } else if terrain_flag {
            5
        } else {
            8
        }
    }

    /// Value for one cell in the plop check. It is 0 outside the city or the zone region. It is 1 on water when the configuration does not support water.
    /// With no network: 8 by zone type unless bit (type & 31) of 0xfc00 is set, then 3 for type 15 and 7 for the others. A network with flag 0x200000 or with no objects gives 3.
    /// Otherwise it gives 3, or 8 for a connection object (type 7) on this cell whose network flag (& 0x1fff) equals `flag_for_network_type`[type] and whose edges match the network's edge types. The first flag mismatch stops the loop.
    fn plopped_lot_cell(
        &self,
        x: i32,
        z: i32,
        water_ok: bool,
        cfg: &Rc<dyn LotConfigurationInterface>,
        rect: &GridRect<i32>,
        rotation: i32,
    ) -> i32 {
        if x < 0 || z < 0 || x >= self.city_cells_x() || z >= self.city_cells_z() {
            return 0;
        }
        {
            let region = self.zone_region();
            if let Some(r) = region.as_ref() {
                let dx = x.wrapping_sub(r.bounds.x1).cast_unsigned();
                let dy = z.wrapping_sub(r.bounds.y1).cast_unsigned();
                if !r.is_cell_set(dx, dy) {
                    return 0;
                }
            }
        }
        if !water_ok && ZoneDeveloperInterface::is_cell_water(self, x, z) {
            return 1;
        }
        let Some(net) = self.get_network(x, z, 0x1f4f) else {
            let zm = self.zone_manager.borrow().clone().expect("this+0x70 (a null call in the original)");
            let zt = zm.get_zone_type(x, z);
            return if (0xfc00u32 >> (zt.cast_unsigned() & 31)) & 1 == 0 {
                8
            } else if zt != 15 {
                7
            } else {
                3
            };
        };
        if net.has_network_flag(0x20_0000) {
            return 3;
        }
        let objs = cfg.get_lot_configuration_object_array();
        let mut r = 3;
        for o in objs.iter() {
            let obj = o;
            if obj.kind != 7 || obj.ids.len() < 3 {
                continue;
            }
            let d = decode_network_connection_object(&**cfg, obj, rect, rotation);
            if d.x != x || d.z != z {
                continue;
            }
            if net.get_network_flag() & 0x1fff != flag_for_network_type(d.network_type) {
                break;
            }
            let e = net.get_edge_types_flag(NetworkManager_eNetworkType(d.network_type)).cast_unsigned();
            if (d.edges_a ^ e) & edge_byte_mask(d.edges_a) == 0 && (d.edges_b ^ e) & edge_byte_mask(e) == 0 {
                r = 8;
            }
        }
        r
    }

    /// If the configuration is compatible with water, [`check_lot_terrain_constraints`] must give 8, otherwise that result is returned. If the area slope of the rect (compatible) is above the maximum slope, the result is 4.
    /// Then the minimum of [`plopped_lot_cell`] over x1..=x2 (outer) and y1..=y2 is taken, starting at 8, and returned unless it is 8.
    /// Last, for each connection object (type 7), its four neighbours inside the city and outside the rect are checked, for bytes of the second edge mask that are set. A network there (the network lookup with mask 0x1f4f, or with `flag_for_network_type`[type] when bit `type` of 0x1f4f is clear) with any flag of 0x600000 makes the result 3 if it was 4 or more, and ends that object's directions. Returns 8 otherwise.
    pub fn can_create_plopped_lot_impl(
        &self,
        rect: GridRect<i32>,
        rotation: i32,
        cfg: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        let cfg = cfg.expect("cISC4LotConfiguration null (the original crashes)");
        let water_ok = cfg.is_compatible_with_water();
        if water_ok {
            let r = self.check_lot_terrain_constraints(rect, rotation, &**cfg);
            if r != 8 {
                return r;
            }
        }
        let ld = self.lot_developer.borrow().clone().expect("this+0x90 (a null call in the original)");
        let slope = ld.get_area_slope(&rect, water_ok);
        let max = cfg.get_maximum_slope();
        if slope > max {
            return 4;
        }
        if rect.x1 <= rect.x2 {
            let mut best = 8;
            for x in rect.x1..=rect.x2 {
                if rect.y1 <= rect.y2 {
                    for z in rect.y1..=rect.y2 {
                        let r = self.plopped_lot_cell(x, z, water_ok, cfg, &rect, rotation);
                        if r <= best {
                            best = r;
                        }
                    }
                }
            }
            if best != 8 {
                return best;
            }
        }
        let objs = cfg.get_lot_configuration_object_array();
        let mut result = 8;
        for o in objs.iter() {
            let obj = o;
            if obj.kind != 7 || obj.ids.len() < 3 {
                continue;
            }
            let d = decode_network_connection_object(&**cfg, obj, &rect, rotation);
            let mask = if (0x1f4fu64 >> (d.network_type & 63)) & 1 != 0 {
                0x1f4f
            } else {
                flag_for_network_type(d.network_type)
            };
            for k in 0..4usize {
                let nx = K_NEXT_Z[k + 1].wrapping_add(d.x);
                let nz = K_NEXT_Z[k].wrapping_add(d.z);
                if nx.cast_unsigned() >= self.city_cells_x().cast_unsigned()
                    || nz.cast_unsigned() >= self.city_cells_z().cast_unsigned()
                {
                    continue;
                }
                if rect.x1 <= nx && rect.y1 <= nz && rect.x2 >= nx && rect.y2 >= nz {
                    continue;
                }
                if d.edges_b & (0xffu32 << (8 * k)) == 0 {
                    continue;
                }
                let Some(net) = self.get_network(nx, nz, mask) else {
                    continue;
                };
                if net.has_any_network_flag(0x60_0000) {
                    if result >= 4 {
                        result = 3;
                    }
                    break;
                }
            }
        }
        result
    }

    /// Clears the output lot. The lot can be created only if the check without a configuration returns 8. Without highlighting, every cell of the rect is recorded with its facing in the highlight record, and the result is true.
    /// Otherwise the lot is created with the facing, or for facing -1, it is created facing the road with an empty list. Returns whether a lot was set.
    pub fn create_lot_if_possible_impl(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Rc<dyn LotInterface>>,
        b6: bool,
        b7: bool,
        _cfg: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        *lot = None;
        if LotManager::can_create_lot(self, x, z, w, h, b6, b7, None) == 8 {
            if self.not_highlighting() == 0 {
                let mut cells = self.cells_178_mut();
                for i in 0..w {
                    for j in 0..h {
                        cells.insert((x.wrapping_add(i), z.wrapping_add(j)), (GridPoint { x, y: z }, facing));
                    }
                }
                return true;
            }
            if facing == -1 {
                let mut facings = Vec::new();
                create_lot_to_face_road(self, x, z, w, h, &mut facings, lot);
            } else {
                LotManager::create_lot(self, x, z, w, h, facing, lot);
            }
        }
        lot.is_some()
    }

    /// Creates a new lot of size w by h at (x, z) with the given facing and initialises it, setting its state to 1. Every cell from x..=max(x+w-1, x) by z..=max(z+h-1, z) (z outer) points to it.
    /// The lot goes into the safe list at the traffic simulation's desired insertion point. If there is none, it is pushed to the back and the lot count increases. Otherwise it is inserted with [`safe_list_add_after`].
    /// Then the empty lot base texture is set via the building development simulation's lot developer. Returns true.
    pub fn create_lot_impl(
        &self,
        x: i32,
        z: i32,
        w: i32,
        h: i32,
        facing: i32,
        lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        let new_lot: Rc<dyn LotInterface> = crate::lot::LotImpl::new(x, z, w, h, facing);
        *lot = Some(new_lot.clone());
        // The lot's reference count matters, because its last release shuts it down. Both AddRefs stay: one for the output lot and one for the lot manager, which is undone by delete_lot's release. Without them a new lot had count 0, and any balanced AddRef/Release pair would shut it down while it was still listed.
        framework::refcount::add_ref(&*new_lot);
        new_lot.init();
        new_lot.set_state(Lot_HabitationState(1), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
        framework::refcount::add_ref(&*new_lot);
        let x2 = x.wrapping_add(w).wrapping_sub(1);
        let z2 = z.wrapping_add(h).wrapping_sub(1);
        let end_z = if z2 < z { z } else { z2 };
        let end_x = if x2 < x { x } else { x2 };
        {
            let mut map = self.lot_map.borrow_mut();
            for zz in z..=end_z {
                for xx in x..=end_x {
                    map[xx.wrap::<usize>()][zz.wrap::<usize>()] = Some(new_lot.clone());
                }
            }
        }
        match ctx().traffic_sim().get_desired_lot_insertion_point() {
            None => {
                self.lots.push_back_node(ByAddress(new_lot.clone()));
                self.lots.count.set(self.lots.count.get().wrapping_add(1));
            }
            Some(it) => {
                safe_list_add_after(&self.lots, &it, ByAddress(new_lot.clone()));
            }
        }
        ctx()
            .building_development_sim()
            .get_lot_developer()
            .expect("GetLotDeveloper")
            .set_empty_lot_base_texture(Some(&new_lot));
        lot.is_some()
    }

    /// Writes version 1, the column count, and the first column's length (0 with no columns). Then every cell is written, column by column, in serialized form. Returns whether there was no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let map = self.lot_map.borrow();
        let nx = map.len().trunc::<u32>();
        let nz = if nx == 0 { 0 } else { map[0].len().trunc::<u32>() };
        s.set_uint32(nx);
        s.set_uint32(nz);
        let su = s;
        for col in map.iter() {
            for cell in col {
                ::av_lib::load_save::write_serializable_rc(su, cell.as_ref());
            }
        }
        !s.get_error()
    }

    /// Sets an init flag to 1. Reads the version, which must be 1, then the column and row counts. Resizes the cell grid, keeping its existing contents, and reads each cell as a lot.
    /// A lot not already in the local set is pushed to the back of the safe list and the lot count increases. A repeat is released; the Rc handles that. Returns whether there was no error.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// Reads the record written by [`ZoneDeveloper::write_impl`], reporting why a record was refused: a version other
    /// than 1, a grid larger than [`MAX_SAVED_LOT_GRID`] on either side, or a truncated stream.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        self.put_loaded_from_save(1);
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(version) });
        }
        let mut seen: framework::libcxx::UnorderedSet<ByAddress<Rc<dyn LotInterface>>, LotPointerHash> =
            framework::libcxx::UnorderedSet::new();
        let nx = read_u32_checked(s)?;
        let nz = read_u32_checked(s)?;
        // A saved grid size beyond any real city is a corrupt save: stop before allocating it.
        if nx > MAX_SAVED_LOT_GRID {
            return Err(LoadError::CountExceedsLimit { count: nx, max: MAX_SAVED_LOT_GRID });
        }
        if nz > MAX_SAVED_LOT_GRID {
            return Err(LoadError::CountExceedsLimit { count: nz, max: MAX_SAVED_LOT_GRID });
        }
        self.lot_map.borrow_mut().resize(nx as usize, Vec::new());
        let su = s;
        for x in 0..nx as usize {
            self.lot_map.borrow_mut()[x].resize(nz as usize, None);
            for z in 0..nz as usize {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let lot: Option<Rc<dyn LotInterface>> =
                    ::av_lib::load_save::read_serializable::<dyn LotInterface>(su, false).ok().flatten();
                self.lot_map.borrow_mut()[x][z] = lot.clone();
                if let Some(l) = lot
                    && seen.insert(ByAddress(l.clone()))
                {
                    self.lots.push_back_node(ByAddress(l));
                    self.lots.count.set(self.lots.count.get().wrapping_add(1));
                }
            }
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

/// Why [`ZoneDeveloper::adopt_lot`] refused a lot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptLotError {
    /// Part of the lot lies outside the lot grid, or its corners are inverted.
    OutOfBounds,
    /// A cell of the lot already belongs to another lot (or to the lot itself).
    Overlap,
}

impl ZoneDeveloper {
    /// Takes over a lot that was read from another city tile and already shifted to its place in this city.
    ///
    /// Every cell of the lot's rectangle must lie inside the lot grid and be free. On success the cells point to the
    /// lot and the lot joins the lot list; on failure nothing changes. The lot is not initialised again and no
    /// message is sent: the caller has the lot's building and decorations adopted through the normal paths.
    pub fn adopt_lot(&self, lot: Rc<dyn LotInterface>) -> Result<(), AdoptLotError> {
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let (Ok(x1), Ok(z1), Ok(x2), Ok(z2)) =
            (usize::try_from(rect.x1), usize::try_from(rect.y1), usize::try_from(rect.x2), usize::try_from(rect.y2))
        else {
            return Err(AdoptLotError::OutOfBounds);
        };
        let mut map = self.lot_map.borrow_mut();
        let width = map.len();
        let height = map.first().map_or(0, Vec::len);
        if x1 > x2 || z1 > z2 || x2 >= width || z2 >= height {
            return Err(AdoptLotError::OutOfBounds);
        }
        if (x1..=x2).any(|x| (z1..=z2).any(|z| map[x][z].is_some())) {
            return Err(AdoptLotError::Overlap);
        }
        for column in &mut map[x1..=x2] {
            for cell in &mut column[z1..=z2] {
                *cell = Some(lot.clone());
            }
        }
        drop(map);
        // The lot manager's reference, as for a lot it creates itself.
        framework::refcount::add_ref(&*lot);
        self.lots.push_back_node(ByAddress(lot));
        self.lots.count.set(self.lots.count.get().wrapping_add(1));
        Ok(())
    }
}

#[cfg(test)]
mod tests_adopt_lot;
#[cfg(test)]
mod tests_creation_order;
#[cfg(test)]
mod tests_draw_street;
#[cfg(test)]
mod tests_lot_insertion;
#[cfg(test)]
mod tests_object_events;
#[cfg(test)]
mod tests_plain_state;
/// Largest column or row count of the saved lot grid that is accepted (a city is at most 256 cells wide).
const MAX_SAVED_LOT_GRID: u32 = 4096;

#[cfg(test)]
mod tests_regions;
#[cfg(test)]
mod tests_streets;
#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod tests_corrupt_saved_grid {
    use super::*;
    use av_testkit::dat::BytesRecord;

    fn stream(version: u16, nx: u32, nz: u32) -> Rc<BytesRecord> {
        let mut b = version.to_le_bytes().to_vec();
        b.extend_from_slice(&nx.to_le_bytes());
        b.extend_from_slice(&nz.to_le_bytes());
        BytesRecord::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, b)
    }

    /// A corrupt saved grid size is rejected before anything is allocated.
    #[test]
    fn huge_saved_grid_is_rejected() {
        let z = ZoneDeveloper::new();
        assert!(!z.read_impl(&*stream(1, u32::MAX, 2)));
        assert!(!z.read_impl(&*stream(1, 2, u32::MAX)));
        assert!(z.lot_map.borrow().is_empty());
    }

    /// An empty grid (a city with no lots) still reads fine.
    #[test]
    fn empty_saved_grid_reads() {
        let z = ZoneDeveloper::new();
        assert!(z.read_impl(&*stream(1, 0, 0)));
    }
}
