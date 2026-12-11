use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::sync::{Mutex, MutexGuard};

use ::av_lib::load_save_help::{LoadError, MAX_VECTOR_COUNT, read_bounded_count};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::class_registry::GuidClock;
use framework::random::Random;

/// Salt of `sRandom`'s seed (`xorl $0x0c09_c0b8` in the initializer; alone when the date's julian
/// day is 0).
pub const RANDOM_SEED_XOR: u32 = 0x0c09_c0b8;

/// `sRandom`: the random source, seeded from the local clock as seconds since Julian day 0 (a program-start generator), xor'd with [`RANDOM_SEED_XOR`] (`static_random_seed`).
/// [`global_init`] seeds it when called. If it was never called, the first use seeds it from the wall clock. The seed comes from the clock either way.
static RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

/// Startup setup: the header constants this file uses (each kept once, where its type lives), the empty static containers of the simulator (declared with the class), and the random source, seeded from the local time (`time`, `localtime`).
pub fn global_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(Random::new(seed).game_static());
}

// Simulator struct, lifecycle, COM interfaces, serialization, monthly simulation, and growth and decline plans.

mod bds_deps {
    pub use std::cell::{Cell, RefCell};
    pub use std::collections::{BTreeMap, BTreeSet};
    pub use std::ffi::c_void;
    pub use std::rc::{Rc, Weak};

    pub use ::av_lib::load_save::write_serializable_rc;

    pub use av_iface::sl;
    pub use av_iface::*;
    pub use framework::libcxx::{LibcxxHash, UnorderedMap, UnorderedSet};
    pub use framework::message2::{
        Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
    };
}
use bds_deps::*;

/// IID of the Object interface, returned by the interface lookup for this object.
pub const IID_IGZUNKNOWN: u32 = 0x1;
/// Class ID of the building development simulator component.
pub const CLSID_BUILDING_DEVELOPMENT_SIMULATOR: u32 = 0x8990_be7a;
/// IID of the `MessageTarget` interface, which resolves to this object's message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET: u32 = 0xe98b_2f57;
/// IID of the `MessageTarget2Interface` interface, which resolves to the second message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// IID used when reading the building map from a stream: the u8 sim grid returned by `GetBuildingMap`.
pub const IID_BUILDING_MAP_GRID: u32 = 0xc9bd_939a;
/// Message type ID for the building-types-updated notification.
pub const MSG_BUILDING_TYPES_UPDATED: u32 = <msg::BuildingTypesUpdated as MessageId>::ID;

/// Resource key of the simulator tunables exemplar (0x6534284a, 0xe7e2c2db, 0xe8da7677).
pub const K_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xe8da_7677 };
/// Tunable properties: construction-resource range (2 u32), demand factor (float), the int at
/// `weight_bonus_1a8`, the stage population multipliers (a list of floats).
pub const PROP_CONSTRUCTION_RANGE: u32 = 0x47e2_c380;
pub const PROP_DEMAND_FACTOR: u32 = 0x47e2_c381;
pub const PROP_F1A8: u32 = 0x47e2_c382;
pub const PROP_STAGE_MULTIPLIERS: u32 = 0x47e2_c383;
/// Notifications subscribed on the message server 2 at init and removed at shutdown.
pub const MS2_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::LotStateChanged,
    msg::TerrainEditA,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::Msg0b99ae81
];
/// Cheat codes registered with the cheat code manager during Init.
pub const CHEAT_IDS: [u32; 3] = [0x4918_65e1, 0x08da_d89a, 0x6ab6_a2d7];
/// Instance id given to the building map that Init creates.
pub const BUILDING_MAP_INSTANCE_ID: u32 = 0x49d5_b678;
/// Demand ids summed by `DoMonthlySimulation` via `GetDemand(id, 0)`.
pub const DEMAND_IDS: [u32; 3] = [0x1001, 0x3001, 0x4001];

pub type DeveloperType = BuildingDevelopmentSimulator_DeveloperType;
pub type GrowthProfile = BuildingDevelopmentSimulator_GrowthProfile;

use framework::x86::cvttss2si;

fn rc_addr<T: ?Sized>(r: &Rc<T>) -> usize {
    Rc::as_ptr(r).cast::<()>() as usize
}

/// Key of the `growth_profiles` map: the `GrowthProfile` compared on all four fields,
/// with the developer compared by address.
#[derive(Clone, Default)]
pub struct GrowthKey(pub GrowthProfile);

impl GrowthKey {
    fn dev_addr(&self) -> usize {
        self.0.developer.as_ref().map_or(0, rc_addr)
    }
}
impl PartialEq for GrowthKey {
    fn eq(&self, o: &Self) -> bool {
        self.dev_addr() == o.dev_addr()
            && self.0.value_8 == o.0.value_8
            && self.0.density_type == o.0.density_type
            && self.0.min_level == o.0.min_level
    }
}
impl Eq for GrowthKey {}

/// Hash of a growth profile key: `ptr << 16 | (f8 & 0x3f) << 10 | (fc & 0x3f) << 4 | (f10 & 0xf)`.
/// The pointer is the Rc's address, so bucket order, and therefore the order Write emits profiles in, depends on heap addresses.
pub struct GrowthProfileHashFunction;
impl LibcxxHash<GrowthKey> for GrowthProfileHashFunction {
    fn hash(k: &GrowthKey) -> usize {
        (k.dev_addr() << 16)
            | (((k.0.value_8.cast_unsigned() & 0x3f) << 10) as usize)
            | (((k.0.density_type.cast_unsigned() & 0x3f) << 4) as usize)
            | ((k.0.min_level & 0xf) as usize)
    }
}

/// A scheduled growth or decline action, with the day it is due.
#[derive(Clone, Default)]
pub struct Plan {
    /// The game day on which the plan becomes due (`ExecuteGrowthPlan`: `today < day` skips it).
    pub day: u32,
    /// The tract's x coordinate.
    pub x: i32,
    /// The tract's z coordinate.
    pub z: i32,
    /// The developer.
    pub developer: Option<Rc<dyn GrowthDeveloperInterface>>,
    pub growth_flags: u8,
}

impl Plan {
    fn profile(&self) -> GrowthProfile {
        GrowthProfile {
            developer: self.developer.clone(),
            value_8: self.x,
            density_type: self.z,
            min_level: self.growth_flags,
        }
    }
}

// Static members of the simulator, initially empty.
thread_local! {
    /// mbStaticInitialized.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    /// mBuildingExemplarKeyMap: building type -> exemplar key.
    pub static BUILDING_EXEMPLAR_KEY_MAP: RefCell<UnorderedMap<u32, PersistResourceKey>> = RefCell::new(UnorderedMap::new());
    /// mBuildingNameMap.
    pub static BUILDING_NAME_MAP: RefCell<UnorderedMap<u32, EngineString>> = RefCell::new(UnorderedMap::new());
    /// mExemplarNameMap.
    pub static EXEMPLAR_NAME_MAP: RefCell<UnorderedMap<u32, EngineString>> = RefCell::new(UnorderedMap::new());
    /// mBuildingProfileMap.
    pub static BUILDING_PROFILE_MAP: RefCell<UnorderedMap<u32, Rc<BuildingOccupant_BuildingProfile>>> = RefCell::new(UnorderedMap::new());
    /// mBuildingFamilyMap: family -> building types.
    pub static BUILDING_FAMILY_MAP: RefCell<UnorderedMap<u32, Vec<u32>>> = RefCell::new(UnorderedMap::new());
    /// mZoneCapacityMap: map<pair<int, unsigned char>, float>.
    pub static ZONE_CAPACITY_MAP: RefCell<BTreeMap<(i32, u8), f32>> = const { RefCell::new(BTreeMap::new()) };
    /// mFoundationKeyMap.
    pub static FOUNDATION_KEY_MAP: RefCell<UnorderedMap<u32, PersistResourceKey>> = RefCell::new(UnorderedMap::new());
    /// mLotRetainingWallKeyMap.
    pub static LOT_RETAINING_WALL_KEY_MAP: RefCell<UnorderedMap<u32, PersistResourceKey>> = RefCell::new(UnorderedMap::new());
    /// mGrowthMarks: map<unsigned int, set<pair<int,int>>>.
    pub static GROWTH_MARKS: RefCell<BTreeMap<u32, BTreeSet<(i32, i32)>>> = const { RefCell::new(BTreeMap::new()) };
}

/// Plain-data core of [`BuildingDevelopmentSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct BuildingDevState {
    /// Whether the simulator is set up (Init sets it, Shutdown clears it).
    pub initialized: u8,
    /// Set by Read (data came from a save).
    pub loaded_from_save: u8,
    /// Terrain sizes read by Init.
    pub terrain_size_70: i32,
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// A map from `DeveloperType` to u8.
    pub map_a0: BTreeMap<DeveloperType, u8>,
    /// Monthly simulation done (`DoIdle` clears).
    pub monthly_state: i32,
    /// `DoIdle`'s position in `developers` (key of the next developer).
    pub idle_developer_key: Option<u32>,
    /// Maps a growth developer to an index into that developer's growth items. The key is the
    /// developer's address (ordered by pointer value), the value is the index into those items.
    pub map_128: BTreeMap<usize, usize>,
    pub map_140: BTreeMap<usize, usize>,
    /// A map from `DeveloperType` to u32: day of the last successful build.
    pub last_build_day: BTreeMap<DeveloperType, u32>,
    /// Construction resources min/max (100, 2000).
    pub min_construction_resources: u32,
    pub max_construction_resources: u32,
    /// Demand factor (0.5).
    pub demand_factor: f32,
    /// Weight bonus (10).
    pub weight_bonus_1a8: i32,
    /// A list of floats: stage population multipliers.
    pub stage_multipliers: Vec<f32>,
    /// Flags (cheats: plumbing, power, caps, debug growth, coffee bar).
    pub flag_1c8: u8,
    pub cheat_ignore_plumbing_flag: u8,
    pub cheat_ignore_power_flag: u8,
    pub cheat_ignore_caps_flag: u8,
    pub cheat_debug_growth_flag: u8,
    pub cheat_coffee_bar_flag: u8,
}

impl BuildingDevState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: 0,
            loaded_from_save: 0,
            terrain_size_70: 0,
            cell_count_x: 0,
            cell_count_z: 0,
            map_a0: BTreeMap::new(),
            monthly_state: 0,
            idle_developer_key: None,
            map_128: BTreeMap::new(),
            map_140: BTreeMap::new(),
            last_build_day: BTreeMap::new(),
            min_construction_resources: 0,
            max_construction_resources: 0,
            demand_factor: 0.0,
            weight_bonus_1a8: 0,
            stage_multipliers: Vec::new(),
            flag_1c8: 0,
            cheat_ignore_plumbing_flag: 0,
            cheat_ignore_power_flag: 0,
            cheat_ignore_caps_flag: 0,
            cheat_debug_growth_flag: 0,
            cheat_coffee_bar_flag: 0,
        }
    }
}

/// The building development simulator. Not repr(C).
/// Subobjects: a message target, a second message target, and a serializable interface (one Rc;
/// the interface lookup hands out the traits).
pub struct BuildingDevelopmentSimulator {
    /// Self handle: `target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<BuildingDevelopmentSimulator>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Taken from the city's occupant manager.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    pub rm: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>>,
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    pub land_value_sim: RefCell<Option<Rc<dyn LandValueSimulatorInterface>>>,
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The building map (a grid of u8 cells).
    pub building_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of occupants (special buildings), in list order.
    pub special_buildings: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    /// A map from u32 keys to growth developers.
    pub developers: RefCell<BTreeMap<u32, Option<Rc<dyn GrowthDeveloperInterface>>>>,
    pub tract_developer: RefCell<Option<Rc<dyn TractDeveloperInterface>>>,
    pub lot_developer: RefCell<Option<Rc<dyn LotDeveloperInterface>>>,
    /// The construction-resource demand.
    pub demand: RefCell<Option<Rc<dyn DemandInterface>>>,
    /// A list of growth plans.
    pub growth_plans: RefCell<Vec<Plan>>,
    /// A list of decline plans.
    pub decline_plans: RefCell<Vec<Plan>>,
    /// A hash map from `GrowthProfile` to u32 (max load factor 1.0).
    pub growth_profiles: RefCell<UnorderedMap<GrowthKey, u32, GrowthProfileHashFunction>>,
    pub plan_count_198: Cell<u32>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<BuildingDevState>,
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

impl BuildingDevelopmentSimulator {
    state_accessors! {
        initialized, set_initialized: u8;
        loaded_from_save, set_loaded_from_save: u8;
        terrain_size_70, set_terrain_size_70: i32;
        cell_count_x, set_cell_count_x: i32;
        cell_count_z, set_cell_count_z: i32;
        monthly_state, set_monthly_state: i32;
        idle_developer_key, set_idle_developer_key: Option<u32>;
        min_construction_resources, set_min_construction_resources: u32;
        max_construction_resources, set_max_construction_resources: u32;
        demand_factor, set_demand_factor: f32;
        weight_bonus_1a8, set_weight_bonus_1a8: i32;
        flag_1c8, set_flag_1c8: u8;
        cheat_ignore_plumbing_flag, set_cheat_ignore_plumbing_flag: u8;
        cheat_ignore_power_flag, set_cheat_ignore_power_flag: u8;
        cheat_ignore_caps_flag, set_cheat_ignore_caps_flag: u8;
        cheat_debug_growth_flag, set_cheat_debug_growth_flag: u8;
        cheat_coffee_bar_flag, set_cheat_coffee_bar_flag: u8;
    }
    state_ref_accessors! {
        map_a0, map_a0_ref, map_a0_mut: BTreeMap<DeveloperType, u8>;
        map_128, map_128_ref, map_128_mut: BTreeMap<usize, usize>;
        map_140, map_140_ref, map_140_mut: BTreeMap<usize, usize>;
        last_build_day, last_build_day_ref, last_build_day_mut: BTreeMap<DeveloperType, u32>;
        stage_multipliers, stage_multipliers_ref, stage_multipliers_mut: Vec<f32>;
    }
}

framework::concrete_slot!(BuildingDevelopmentSimulator);

impl BuildingDevelopmentSimulator {
    /// Starts every member zeroed or empty, with the unordered map's max load factor at 1.0 (the `UnorderedMap` default).
    /// The tunable fields at the end are left at 0 here.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                ref_count: framework::refcount::RefCount::new(0),
                ms2: RefCell::new(None),
                city: RefCell::new(None),
                occupant_manager: RefCell::new(None),
                rm: RefCell::new(None),
                zone_manager: RefCell::new(None),
                lot_manager: RefCell::new(None),
                land_value_sim: RefCell::new(None),
                power_sim: RefCell::new(None),
                terrain: RefCell::new(None),
                building_map: RefCell::new(None),
                special_buildings: RefCell::new(Vec::new()),
                developers: RefCell::new(BTreeMap::new()),
                tract_developer: RefCell::new(None),
                lot_developer: RefCell::new(None),
                demand: RefCell::new(None),
                growth_plans: RefCell::new(Vec::new()),
                decline_plans: RefCell::new(Vec::new()),
                growth_profiles: RefCell::new(UnorderedMap::new()),
                plan_count_198: Cell::new(0),
                st: RefCell::new(BuildingDevState::new()),
            });
            BuildingDevelopmentSimulator::publish_concrete(&rc);
            rc
        }
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Increments the reference count.
    pub fn add_ref_impl(&self) -> u32 {
        self.ref_count.add_ref()
    }

    /// Decrements the reference count while it is above 1 and returns the new count (compared as signed).
    /// Otherwise runs Shutdown and frees the object (here the last Rc frees it), returning 0.
    pub fn release_impl(&self) -> u32 {
        self.ref_count.release_signed(|| {
            self.shutdown_impl();
        })
    }

    /// Runs once: unregisters the simulator from the game's service and clears the static maps.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(false));
        ctx().sc4().unregister_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow_mut().clear());
        BUILDING_NAME_MAP.with(|m| m.borrow_mut().clear());
        EXEMPLAR_NAME_MAP.with(|m| m.borrow_mut().clear());
        BUILDING_PROFILE_MAP.with(|m| m.borrow_mut().clear());
        BUILDING_FAMILY_MAP.with(|m| m.borrow_mut().clear());
        ZONE_CAPACITY_MAP.with(|m| m.borrow_mut().clear());
        FOUNDATION_KEY_MAP.with(|m| m.borrow_mut().clear());
        LOT_RETAINING_WALL_KEY_MAP.with(|m| m.borrow_mut().clear());
        // The tail of the mBuildingProfileMap entries (R8-O0-29), cleared with the map.
        BUILDING_PROFILE_EXT.with(|m| m.borrow_mut().clear());
        true
    }

    /// Posts a building-types-updated message if the message service is available: type 0xa783ebc8, data2 = the size of the building exemplar key map, void1 = 0, flags 0.
    pub fn post_building_types_updated_message() {
        let Some(ms2) = sl_ms2() else { return };
        let m = StandardMessage::new();
        m.set_type(MSG_BUILDING_TYPES_UPDATED);
        m.set_data(1, 0);
        let n = BUILDING_EXEMPLAR_KEY_MAP.with(|k| k.borrow().len()) as u64;
        m.set_data(2, n);
        let m: MessageRef = m;
        ms2.message_post(&m, false);
    }

    /// For every lot configuration whose primary building object names ids, each id becomes a set of building types: a building family expands to its types, otherwise the id is a type if it is in the exemplar key map. The map is iterated in its own order.
    /// A type counts when its exemplar cannot be loaded from the resource manager, or when the exemplar's occupant size fits the lot (cell width and depth times size, with 0.001 m slack; x and z swapped for orientations 1 and 3).
    /// A counted type with a purpose has capacity (u16 from its profile) / `(int)(x*z)` + 0.5, at least 1.0 when non-zero, and raises the zone capacity entry for (zone, purpose*4 + wealth + 1) for every zone 0..15 the configuration accepts.
    /// Like operator[] on the exemplar key and profile maps, a missing type gets a default entry.
    pub fn calculate_max_capacity(&self) {
        Self::calculate_max_capacity_static();
    }

    /// Static form of `calculate_max_capacity`, usable without an instance.
    pub fn calculate_max_capacity_static() {
        let lcm = ctx().lot_configuration_manager();
        let map = lcm.get_lot_configuration_map();
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let city = ctx().city();
        for (_, lc) in map.iter() {
            let (mut sx, mut sz) = (0u32, 0u32);
            lc.get_size(&mut sx, &mut sz);
            // imull (32 bits), then cvtsi2ss of the int.
            let area = sx.wrapping_mul(sz);
            let cell_x = city.cell_width_x();
            let cell_z = city.cell_width_z();
            let Some(obj) = lc.get_primary_building_configuration_object() else { continue };
            // The original re-reads the vector's end on every id; nothing here changes it.
            let ids = lot_object(&obj).ids.clone();
            if ids.is_empty() {
                continue;
            }
            // cvtsi2ss of the u32 zero-extended to 64 bits: exact.
            let lot_w = cell_x * sx.to_f32_lossy();
            let lot_d = cell_z * sz.to_f32_lossy();
            let area_f = area.cast_signed().to_f32_lossy();
            for id in ids {
                let mut types: UnorderedSet<u32> = UnorderedSet::new();
                match BUILDING_FAMILY_MAP.with(|m| m.borrow().get(&id).cloned()) {
                    Some(fam) => {
                        for &f in &fam {
                            types.insert(f);
                        }
                    }
                    None => {
                        if BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().contains(&id)) {
                            types.insert(id);
                        }
                    }
                }
                for &t in types.iter() {
                    let key = BUILDING_EXEMPLAR_KEY_MAP.with(|m| {
                        *m.borrow_mut().get_or_insert_with(t, || PersistResourceKey {
                            type_id: 0,
                            group_id: 0,
                            instance_id: 0,
                        })
                    });
                    let ex =
                        rm.get_resource(&key, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>());
                    // An exemplar without an occupant size always counts.
                    let size_prop = ex
                        .as_ref()
                        .and_then(|ex| ex.as_isc_property_holder())
                        .and_then(|h| h.get_property(PROP_OCCUPANT_SIZE));
                    let counts = match &size_prop {
                        None => true,
                        Some(p) => {
                            let var = p.get_property_value();
                            let size = var.float32_values();
                            let o = lc
                                .get_primary_building_configuration_object()
                                .expect("objeto primário null (the original crashes)");
                            let o = lot_object(&o);
                            // The count is not checked: a short array reads as 0.
                            let s0 = size.first().copied().unwrap_or_default();
                            let s2 = size.get(2).copied().unwrap_or_default();
                            let (a, b) = if (o.byte_2 | 2) == 3 { (s2, s0) } else { (s0, s2) };
                            let ha = a * 0.5;
                            let left = o.x - ha;
                            let right = ha + o.x;
                            let hb = b * 0.5;
                            let top = o.z - hb;
                            let bottom = hb + o.z;
                            left + 0.001 >= 0.0
                                && top + 0.001 >= 0.0
                                && lot_w >= right + -0.001
                                && lot_d >= bottom + -0.001
                        }
                    };
                    if counts {
                        let prof = BUILDING_PROFILE_MAP.with(|m| {
                            m.borrow_mut().get_or_insert_with(t, || Rc::new(BuildingProfile::default())).clone()
                        });
                        if prof.purpose != 0 {
                            // Reads the 16-bit capacity, divides it by the area, and adds 0.5.
                            // The result is raised to at least 1.0 when the capacity is not zero.
                            let cap16 = prof.word_8.trunc::<u16>();
                            let v = i32::from(cap16).to_f32_lossy() / area_f + 0.5;
                            let cap = if cap16 != 0 { if 1.0 > v { 1.0 } else { v } } else { v };
                            let sub =
                                prof.wealth.wrapping_add(prof.purpose.wrapping_mul(4)).wrapping_add(1).trunc::<u8>();
                            for zone in 0..16i32 {
                                if lc.is_compatible_with_zone_type(zone) {
                                    ZONE_CAPACITY_MAP.with(|m| {
                                        let mut m = m.borrow_mut();
                                        match m.get_mut(&(zone, sub)) {
                                            // ucomiss + jbe: NaN keeps the old value.
                                            Some(e) => {
                                                if cap > *e {
                                                    *e = cap;
                                                }
                                            }
                                            None => {
                                                m.insert((zone, sub), cap);
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    }
                    // Releases the local handle.
                    drop(ex);
                }
            }
        }
    }

    /// Sets the tunable defaults: 100, 2000, 0.5 and 10.
    /// If the tuning exemplar (`K_TUNING_KEY`) is found, overrides them from its fields: a pair of u32 values, a float, an int and a float vector.
    /// Returns whether the exemplar was found.
    pub fn read_simulator_tunable_values(&self) -> bool {
        self.set_min_construction_resources(100);
        self.set_max_construction_resources(2000);
        self.set_demand_factor(0.5);
        let mut fc: i32 = 10;
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let ex =
            rm.get_resource(&K_TUNING_KEY, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>());
        let found = ex.is_some();
        if let Some(ex) = ex {
            let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
            if let Some(p) = h.get_property(PROP_CONSTRUCTION_RANGE) {
                let v = p.get_property_value();
                let a = v.uint32_values();
                // The count is not checked: a short array reads as 0.
                self.set_min_construction_resources(a.first().copied().unwrap_or_default());
                self.set_max_construction_resources(a.get(1).copied().unwrap_or_default());
            }
            let mut f = self.demand_factor();
            prop_f32(h.as_ref(), PROP_DEMAND_FACTOR, &mut f);
            self.set_demand_factor(f);
            let mut u = fc.cast_unsigned();
            prop_u32(h.as_ref(), PROP_F1A8, &mut u);
            fc = u.cast_signed();
            prop_f32s(h.as_ref(), PROP_STAGE_MULTIPLIERS, &mut self.stage_multipliers_mut());
        }
        self.set_weight_bonus_1a8(fc);
        found
    }

    /// Runs once. Calls static init, then, if a resource manager is available, loads the resource list for the building type and initialises dynamic data from each exemplar key.
    /// Then reads the tunable values.
    /// If the simulator was not loaded from a save, sets each key of the developer-status map to 0, in key order.
    /// Fills the empty service handles from the game services (resource manager, city, its occupant manager, zone manager, lot manager, land value sim, power sim, terrain), each reference-counted. Terrain's extents are `CellCountX` + 1, `CellCountX` and `CellCountZ`.
    /// If there is no building map, creates a one-byte cell grid with tract size 1 and instance id `BUILDING_MAP_INSTANCE_ID`.
    /// If there is no demand, creates one, adds a reference, initialises it, sets supply to 100.0 and demand to 0.0; otherwise initialises the existing one.
    /// The lot and tract developer handles are set up here as well.
    /// If there is no MS2 handle: obtains the MS2 service, registers this for the five `MS2_NOTIFICATIONS` in order, and registers the `PlaceBuilding` command with the command server (no handler).
    /// Adds this as an agent for kinds 0, 4, 6 and 10.
    /// With the cheat code manager: registers the cheat codes `HowDryIAm`, `FightThePower` and Barstuck (`CHEAT_IDS`) and adds this for their notifications.
    /// Returns true.
    pub fn init_impl(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        self.set_initialized(1);
        Self::static_init(std::ptr::null_mut());
        if ctx().try_rm().is_some()
            && let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots()
            && let Some(keys) = rm.get_available_resource_list_for_type(0x6534_284a)
        {
            for k in &keys {
                self.init_dynamic_data_from_exemplar(k);
            }
        }
        self.read_simulator_tunable_values();
        if self.loaded_from_save() == 0 {
            let keys: Vec<u32> = self.developers.borrow().keys().copied().collect();
            let mut a0 = self.map_a0_mut();
            for k in keys {
                a0.insert(BuildingDevelopmentSimulator_DeveloperType(k), 0);
            }
        }
        if self.rm.borrow().is_none() {
            *self.rm.borrow_mut() = ctx().try_rm();
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.occupant_manager.borrow().is_none() {
            let city = self.city.borrow().clone().expect("+0x30");
            *self.occupant_manager.borrow_mut() =
                Some(city.get_occupant_manager().expect("GetOccupantManager null (the original crashes)"));
        }
        if self.zone_manager.borrow().is_none() {
            *self.zone_manager.borrow_mut() = Some(ctx().zone_manager());
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = Some(ctx().lot_manager());
        }
        if self.land_value_sim.borrow().is_none() {
            *self.land_value_sim.borrow_mut() = Some(ctx().land_value_sim());
        }
        if self.power_sim.borrow().is_none() {
            *self.power_sim.borrow_mut() = Some(ctx().power_sim());
        }
        if self.terrain.borrow().is_none() {
            let t = ctx().terrain();
            *self.terrain.borrow_mut() = Some(t.clone());
            self.set_terrain_size_70(t.cell_count_x().wrapping_add(1));
            self.set_cell_count_x(t.cell_count_x());
            self.set_cell_count_z(t.cell_count_z());
        }
        if self.building_map.borrow().is_none() {
            let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
            // Sets the reference count to 1 and marks the object initialized:
            // it adds a reference and initializes it.
            framework::refcount::add_ref(&*g); // Adds a reference to the handle.
            g.init();
            let g: Rc<dyn SimGridInterface<u8>> = g;
            *self.building_map.borrow_mut() = Some(g.clone());
            g.set_tract_size(1);
            g.set_instance_id(BUILDING_MAP_INSTANCE_ID);
        }
        let demand = self.demand.borrow().clone();
        if let Some(d) = demand {
            d.init();
        } else {
            let d: Rc<dyn DemandInterface> = Rc::new(::av_lib::demand::Demand::new());
            *self.demand.borrow_mut() = Some(d.clone());
            framework::refcount::add_ref(&*d); // Adds a reference to the handle.
            d.init();
            d.set_supply_value(100.0f32);
            d.set_demand_value(0.0f32);
        }
        if self.lot_developer.borrow().is_none() {
            *self.lot_developer.borrow_mut() = Some(ctx().lot_developer());
        }
        if self.tract_developer.borrow().is_none() {
            *self.tract_developer.borrow_mut() = Some(ctx().tract_developer());
        }
        let target = self.target();
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original crashes)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = target.as_ref() {
                MS2_NOTIFICATIONS.add(&*ms2, t);
            }
            register_place_building_command();
        }
        let sim = ctx().simulator();
        let name = EngineString::from_str("cSC4BuildingDevelopmentSimulator");
        for f in [0, 4, 6, 10] {
            sim.add_agent(target.as_ref(), f, &name, 2);
        }
        if let Some(any) = ctx().try_ccm() {
            let ccm = any;
            for (id, code) in [(CHEAT_IDS[0], "HowDryIAm"), (CHEAT_IDS[1], "FightThePower"), (CHEAT_IDS[2], "Barstuck")]
            {
                ccm.register_cheat_code(id, code);
                if let Some(t) = target.as_ref() {
                    ccm.add_notification2(t, id);
                }
            }
        }
        true
    }

    /// Shuts the simulator down.
    pub fn shutdown_impl(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.set_initialized(0);
        // Unregisters the notification and the cheat code for each of the cheat IDs.
        // Unlike the original game, the cheat-code manager has no trait in the port, so these pairs
        // are skipped.
        let target = self.target();
        if let Some(sim) = self.city.borrow().as_ref().expect("+0x30 city null (the original crashes)").get_simulator()
        {
            sim.remove_agent_by_target(target.as_ref());
        }
        if let Some(ms2) = self.ms2.borrow_mut().take()
            && let Some(t) = target.as_ref()
        {
            MS2_NOTIFICATIONS.remove(&*ms2, t);
        }
        unregister_place_building_command();
        let devs = std::mem::take(&mut *self.developers.borrow_mut());
        for d in devs.values().flatten() {
            d.shutdown();
        }
        drop(devs);
        // Each occupant is released: the Rcs are dropped with the list.
        self.special_buildings.borrow_mut().clear();
        self.growth_plans.borrow_mut().clear();
        self.decline_plans.borrow_mut().clear();
        self.map_128_mut().clear();
        self.map_140_mut().clear();
        self.growth_profiles.borrow_mut().clear();
        self.map_a0_mut().clear();
        self.building_map.borrow_mut().take();
        if let Some(d) = self.demand.borrow_mut().take() {
            d.shutdown();
        }
        self.tract_developer.borrow_mut().take();
        self.lot_developer.borrow_mut().take();
        self.land_value_sim.borrow_mut().take();
        self.terrain.borrow_mut().take();
        self.power_sim.borrow_mut().take();
        self.zone_manager.borrow_mut().take();
        self.lot_manager.borrow_mut().take();
        self.city.borrow_mut().take();
        self.rm.borrow_mut().take();
        self.occupant_manager.borrow_mut().take();
        GROWTH_MARKS.with(|m| m.borrow_mut().clear());
        true
    }

    /// Writes version 4 of the state: the building map and demand (as serializable objects), the developers (count, then key and object), the special buildings, the developer-status map (u32 key, u8), the growth marks (key, count, then pairs as two signed 32-bit ints).
    /// Then the growth profiles in bucket-list order (developer, three u8 values, u32 value), and three flags. Returns whether the stream has no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        if s.get_error() {
            return false;
        }
        s.set_uint16(4);
        let unk = s;
        let w = |o: Option<Rc<dyn Object>>| {
            write_serializable_rc(unk, o.as_ref());
        };
        w(self.building_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        w(self.demand.borrow().clone().map(|g| g as Rc<dyn Object>));
        let devs = self.developers.borrow();
        s.set_uint32(devs.len().trunc::<u32>());
        for (k, d) in devs.iter() {
            s.set_uint32(*k);
            w(d.clone().map(|g| g as Rc<dyn Object>));
        }
        let sp = self.special_buildings.borrow();
        s.set_uint32(sp.len().trunc::<u32>());
        for o in sp.iter() {
            w(o.clone().map(|g| g as Rc<dyn Object>));
        }
        let a0 = self.map_a0_ref();
        s.set_uint32(a0.len().trunc::<u32>());
        for (k, v) in a0.iter() {
            s.set_uint32(k.0);
            s.set_uint8(*v);
        }
        GROWTH_MARKS.with(|m| {
            let m = m.borrow();
            s.set_uint32(m.len().trunc::<u32>());
            for (k, set) in m.iter() {
                s.set_uint32(*k);
                s.set_uint32(set.len().trunc::<u32>());
                for (a, b) in set {
                    s.set_sint32(*a);
                    s.set_sint32(*b);
                }
            }
        });
        let gp = self.growth_profiles.borrow();
        s.set_uint32(gp.len().trunc::<u32>());
        for (k, v) in gp.iter() {
            w(k.0.developer.clone().map(|g| g as Rc<dyn Object>));
            s.set_sint32(k.0.value_8);
            s.set_sint32(k.0.density_type);
            s.set_uint8(k.0.min_level);
            s.set_uint32(*v);
        }
        // Writes the cheat-ignore-plumbing flag as a single byte.
        s.set_uint8(self.cheat_ignore_plumbing_flag());
        s.set_uint8(self.cheat_ignore_power_flag());
        s.set_uint8(self.cheat_ignore_caps_flag());
        !s.get_error()
    }

    /// Reads back what Write produced; the version must be 4, and the simulator is marked as loaded from a save.
    /// Containers are not cleared first: map inserts overwrite existing keys, and the special-building list appends entries (including nulls).
    /// Every list entry takes bytes from the record, so a stored count the record cannot supply ends at the first stream error: that entry is not added and the read fails.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read_impl`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        let mut ver: u16 = 0;
        if !s.get_uint16(&mut ver) {
            return Err(LoadError::StreamError);
        }
        if ver != 4 {
            return Err(LoadError::UnsupportedVersion { expected: 4, got: u32::from(ver) });
        }
        self.set_loaded_from_save(1);
        let unk = s;
        // A null reference is a legitimate record entry; only a decode error or a stream error fails the load.
        let Ok(g) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<u8>>(unk, false) else {
            return Err(LoadError::MissingRequiredObject("serializable object"));
        };
        *self.building_map.borrow_mut() = g;
        let Ok(d) = ::av_lib::load_save::read_serializable::<dyn DemandInterface>(unk, false) else {
            return Err(LoadError::MissingRequiredObject("serializable object"));
        };
        *self.demand.borrow_mut() = d;
        let mut n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        for _ in 0..n {
            let mut k: u32 = 0;
            s.get_uint32(&mut k);
            let Ok(dev) = ::av_lib::load_save::read_serializable::<dyn GrowthDeveloperInterface>(unk, false) else {
                return Err(LoadError::MissingRequiredObject("growth developer"));
            };
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            // A null developer is kept as stored; the users of the list skip it.
            self.developers.borrow_mut().insert(k, dev);
        }
        n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        for _ in 0..n {
            let o: Option<Rc<dyn OccupantInterface>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            self.special_buildings.borrow_mut().push(o);
        }
        n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        for _ in 0..n {
            let mut k: u32 = 0;
            s.get_uint32(&mut k);
            let mut v: u8 = 0;
            s.get_uint8(&mut v);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            self.map_a0_mut().insert(BuildingDevelopmentSimulator_DeveloperType(k), v);
        }
        n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        for _ in 0..n {
            let mut k: u32 = 0;
            s.get_uint32(&mut k);
            let mut c: u32 = 0;
            s.get_uint32(&mut c);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let complete = GROWTH_MARKS.with(|m| {
                let mut m = m.borrow_mut();
                let set = m.entry(k).or_default();
                for _ in 0..c {
                    let (mut a, mut b) = (0i32, 0i32);
                    s.get_sint32(&mut a);
                    s.get_sint32(&mut b);
                    if s.get_error() {
                        return Err(LoadError::StreamError);
                    }
                    set.insert((a, b));
                }
                Ok(())
            });
            complete?;
        }
        n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        for _ in 0..n {
            let dev: Option<Rc<dyn GrowthDeveloperInterface>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            let mut p = GrowthProfile { developer: dev, value_8: 0, density_type: 0, min_level: 0 };
            s.get_sint32(&mut p.value_8);
            s.get_sint32(&mut p.density_type);
            s.get_uint8(&mut p.min_level);
            let mut v: u32 = 0;
            s.get_uint32(&mut v);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            *self.growth_profiles.borrow_mut().get_or_insert_with(GrowthKey(p), || 0) = v;
        }
        // operator>>(IStream&, bool&): GetUint8, != 0.
        for set in
            [Self::set_cheat_ignore_plumbing_flag, Self::set_cheat_ignore_power_flag, Self::set_cheat_ignore_caps_flag]
        {
            let mut b: u8 = 0;
            s.get_uint8(&mut b);
            set(self, u8::from(b != 0));
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Runs once a month. Sets the supply of the demand object to the sum of the demand values for `DEMAND_IDS`, multiplied by the factor tunable and truncated to unsigned, then clamped between the two supply-bound tunables.
    /// Then starts a map update on every developer in key order.
    pub fn do_monthly_simulation(&self) {
        if self.monthly_state() != 0 {
            return;
        }
        let ds = ctx().demand_sim();
        let v = |id: u32| ds.get_demand(id, 0).expect("GetDemand null (the original crashes)").query_supply_value();
        let first_value = v(DEMAND_IDS[0]);
        let second_value = v(DEMAND_IDS[1]);
        let third_value = v(DEMAND_IDS[2]);
        let weighted_sum = (second_value + first_value + third_value) * self.demand_factor();
        let truncated = cvttss2si(weighted_sum).cast_unsigned();
        let floored = self.min_construction_resources().max(truncated);
        let clamped = floored.min(self.max_construction_resources());
        if let Some(demand) = self.demand.borrow().clone() {
            demand.set_supply_value(clamped.cast_signed().to_f32_lossy());
        }
        for d in self.developer_list() {
            d.start_map_update();
        }
        self.set_monthly_state(1);
    }

    /// Does nothing for an empty rect. Collects the lots in the rect.
    /// A mode outside 1..3 only updates each lot's elements for that mode.
    /// For modes 1..3: a lot whose centre altitude minus the centre's y is between -1 and 2 (NaN passes), and whose slope change is at most `MAX_SLOPE_CHANGE`, gets its elements updated.
    /// The slope change is the arctangent of the current slope over cell width minus the arctangent of the slope at construction over cell width.
    /// Otherwise a demolishable lot is queued for demolition, and any other lot is rezoned to 0 over its bounding rect.
    /// Then demolishes the queued lots, and unless mode is 3, a positive cost is paid from the budget funds.
    /// A scratch grid that would be allocated and never read is omitted.
    /// Arctangent uses the x86 libm implementation from `framework::x86_libm`.
    pub fn do_terrain_changed(&self, rect: &GridRect<i32>, mode: u32) {
        if rect.y1 > rect.y2 || rect.x1 > rect.x2 {
            return;
        }
        let lot_manager = self.lot_manager.borrow().clone().expect("+0x50 null (the original crashes)");
        let lot_developer = || self.lot_developer.borrow().clone().expect("+0xd8 null (the original crashes)");
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        lot_manager.get_lots_in_cell_rect(&mut lots, rect.x1, rect.y1, rect.x2, rect.y2, false);
        if mode.wrapping_sub(1) > 2 {
            for lot in &lots {
                lot_developer().update_lot_elements(Some(lot), mode);
            }
            return;
        }
        let mut doomed: Vec<Rc<dyn LotInterface>> = Vec::new();
        for lot in &lots {
            let mut c = [0f32; 3];
            lot.get_center(&mut c);
            let lot_y = c[1];
            let terrain = self.terrain.borrow().clone().expect("+0x68 null (the original crashes)");
            let alt = TerrainMapInterface::get_altitude(&*terrain, c[0], c[2]);
            // Into a local the function never reads again (-0xf0).
            let mut unused = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut unused);
            let d = alt - lot_y;
            let steep = if -1.0 > d || d > 2.0 {
                true
            } else {
                let built = lot.get_slope_at_time_of_construction();
                let now = lot_developer().get_lot_slope(Some(lot), false);
                let w = self.city.borrow().as_ref().expect("+0x30 null (the original crashes)").cell_width_x();
                let a0 = framework::x86_libm::atanf(built / w);
                let a1 = framework::x86_libm::atanf(now / w);
                // ucomiss + jbe: NaN takes the UpdateLotElements path.
                a1 - a0 > MAX_SLOPE_CHANGE
            };
            if !steep {
                lot_developer().update_lot_elements(Some(lot), mode);
            } else if lot.is_in_demolishable_state() {
                doomed.push(lot.clone());
            } else {
                let mut b = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut b);
                let w = (b.x2.cast_unsigned()).wrapping_add(1).wrapping_sub(b.x1.cast_unsigned());
                let h = (b.y2.cast_unsigned()).wrapping_add(1).wrapping_sub(b.y1.cast_unsigned());
                let words = (h >> 5) + 1 - u32::from((h & 0x1f) < 1);
                // Region with every bit set, covering the whole grid.
                let mut region = CellRegion {
                    bounds: b,
                    unused_10: 0,
                    width: w,
                    height: h,
                    row_word_count: words,
                    rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
                };
                let zm = self.zone_manager.borrow().clone().expect("+0x48 null (the original crashes)");
                zm.place_zone(&mut region, 0, true, mode != 3, false, true, true, None, None, None);
            }
        }
        let mut cost: i64 = 0;
        ctx().demolition().demolish_lots(
            true,
            &doomed,
            Demolition_PrivilegeType(0),
            1,
            true,
            None,
            Some(&mut cost),
            None,
        );
        if mode != 3 && cost > 0 {
            let budget = ctx().budget_sim();
            let funds = budget.get_total_funds();
            budget.set_total_funds(funds.wrapping_sub(cost));
        }
    }

    fn today() -> u32 {
        let sim = ctx().simulator();
        sim.get_sim_date().expect("GetSimDate null (the original crashes)").day_number()
    }

    fn source_demand_value(p: &Plan) -> f32 {
        let d = p.developer.as_ref().expect("plan without a developer (the original crashes)");
        d.get_source_demand().expect("GetSourceDemand null (the original crashes)").query_active_demand_value()
    }

    /// Walks the growth plans due today (day <= today). A plan whose source demand truncates below 6 is dropped.
    /// Otherwise calls Grow on the developer: on success, records today's day for the subtype and drops the plan, then stops.
    /// On failure, checks the last outcome: code 20 keeps the plan and stops; codes in mask 0x47dc00 record today for the profile unless the bool result is set; any other code drops the plan and continues.
    pub fn execute_growth_plan(&self) {
        let today = Self::today();
        let mut i = 0;
        loop {
            let plan = {
                let plans = self.growth_plans.borrow();
                if i >= plans.len() {
                    return;
                }
                plans[i].clone()
            };
            if today < plan.day {
                i += 1;
                continue;
            }
            if cvttss2si(Self::source_demand_value(&plan)) < 6 {
                self.growth_plans.borrow_mut().remove(i);
                continue;
            }
            let profile = plan.profile();
            let mut outcomes: Vec<TractDeveloper_Outcome> = Vec::new();
            let mut flag = false;
            let tract = self.tract_developer.borrow().clone().expect("+0xd0 null (the original crashes)");
            let r = tract.grow(&profile, &mut outcomes, &mut flag);
            if r > 0 {
                let sub = plan.developer.as_ref().unwrap().get_sub_type();
                self.last_build_day_mut()
                    .insert(BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()), today);
                self.growth_plans.borrow_mut().remove(i);
                return;
            }
            // l96.f0->f10: the value of the list's last node (an empty list reads its own size, 0).
            let last = outcomes.last().map_or(0, |o| o.0);
            if last <= 22 && (0x47dc00u64 >> last) & 1 != 0 {
                if !flag {
                    *self.growth_profiles.borrow_mut().get_or_insert_with(GrowthKey(profile), || 0) = today;
                }
            } else if last == 20 {
                return;
            }
            self.growth_plans.borrow_mut().remove(i);
        }
    }

    /// Walks the decline plans due today. A plan whose source demand truncates above -20 is dropped.
    /// Otherwise calls Decline on the developer and drops the plan; a positive result stops the walk.
    pub fn execute_decline_plan(&self) {
        let today = Self::today();
        let mut i = 0;
        loop {
            let plan = {
                let plans = self.decline_plans.borrow();
                if i >= plans.len() {
                    return;
                }
                plans[i].clone()
            };
            if today < plan.day {
                i += 1;
                continue;
            }
            if cvttss2si(Self::source_demand_value(&plan)) > -20 {
                self.decline_plans.borrow_mut().remove(i);
                continue;
            }
            let profile = plan.profile();
            let tract = self.tract_developer.borrow().clone().expect("+0xd0 null (the original crashes)");
            let r = tract.decline(&profile);
            self.decline_plans.borrow_mut().remove(i);
            if r > 0 {
                return;
            }
        }
    }
}

/// Frees the tunable fields and the containers; the members' own drops do this.
/// Interface pointers are not released here (Shutdown does that).
impl Drop for BuildingDevelopmentSimulator {
    fn drop(&mut self) {}
}

/// Largest slope change that `UpdateLotElements` absorbs in `DoTerrainChanged`: 5 degrees in radians.
pub const MAX_SLOPE_CHANGE: f32 = 0.087_266_47;

/// The concrete LotConfigObject behind the interface.
fn lot_object(o: &Rc<LotConfigObject>) -> &::av_networks::lot_configuration::LotConfigurationObject {
    o
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u32;

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, `std::vector`<float>&):
/// the vector resized to the count and filled from `RefFloat32()`.
fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    *out = var.float32_values();
    true
}

// ---------------------------------------------------------------------------------------------
// R7-O0-25b: growth/decline planning, the static type tables and the small helpers.
// ---------------------------------------------------------------------------------------------

/// Occupant type used when checking whether a location is free for a new building (first occupant in a standard city cell).
pub const LOCATION_OCCUPANT_TYPE: u32 = 0x2781_28a0;
/// Property id for demolition cost (a 64-bit value).
pub const PROP_DEMOLITION_COST: u32 = 0x099a_facd;
/// Property id for occupant size, three floats.
pub const PROP_OCCUPANT_SIZE: u32 = 0x2781_2810;
/// Property id for foundation height, a float.
pub const PROP_FOUNDATION_HEIGHT: u32 = 0x88fc_c3e3;
/// Property id for building categories, a list of u32.
pub const PROP_BUILDING_CATEGORIES: u32 = 0xaa1d_d396;
/// Property id for each category bit (31 entries).
pub const K_PROPERTY_ID_FOR_CATEGORY_BIT: [u32; 31] = [
    0x1000, 0x1001, 0x1002, 0x1003, 0x1004, 0x1005, 0x1006, 0x1300, 0x1301, 0x1302, 0x1400, 0x1401, 0x1402, 0x1500,
    0x1501, 0x1502, 0x1503, 0x1504, 0x1505, 0x1506, 0x1507, 0x1508, 0x1509, 0x150a, 0x150b, 0x2000, 0x2001, 0x2002,
    0x3000, 0x3001, 0x3002,
];

thread_local! {
    /// File-level scratch value: the developer whose growth marks the IsTractUnmarked key reads; set just before the removal pass.
    pub static IS_TRACT_UNMARKED_CURRENT_DEVELOPER: Cell<u32> = const { Cell::new(0) };
}

/// Gets the exemplar resource for the key from `rm`, the resource manager.
fn rm_get_exemplar(
    rm: &dyn persist::iface::PersistResourceManagerInterface,
    key: &PersistResourceKey,
) -> Option<Rc<dyn ResExemplarInterface>> {
    sl::rm_get::<dyn ResExemplarInterface>(rm, key)
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, long long&).
fn prop_i64(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<i64> {
    let h = h?;
    let p = h.get_property(id)?;
    let mut out = 0i64;
    (p.get_property_value().get_val_sint64(&mut out) & 0xff != 0).then_some(out)
}

/// Fills `out` with the property's u32 values, taking as many as the property's count.
fn prop_u32s(h: Option<&dyn PropertyHolderInterface>, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(h) = h else { return false };
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    *out = var.uint32_values();
    true
}

impl BuildingDevelopmentSimulator {
    /// The developers in key order. The original walks the live tree on every pass;
    /// nothing changes it meanwhile. Null developers are skipped.
    fn developer_list(&self) -> Vec<Rc<dyn GrowthDeveloperInterface>> {
        self.developers.borrow().values().filter_map(Clone::clone).collect()
    }

    /// `dev->GetSourceDemand()` (slot 18) ->`QueryActiveDemandValue()` (slot 12).
    fn active_demand(d: &dyn GrowthDeveloperInterface) -> f32 {
        d.get_source_demand().expect("GetSourceDemand null (the original crashes)").query_active_demand_value()
    }

    /// Clears the growth plans. Each developer starts at the beginning of its growth list.
    /// A developer's weight is its truncated active demand plus the weight tunable when the demand is 6 or more.
    /// The total item count is stored in the plan counter when that counter is zero.
    /// While some weighted developer has items left, picks one at random, weighted by weight. Its next item becomes a plan due on the current sequence number, unless the recent-tract record holds this tract with a day newer than the plan counter, or a developer with the same purpose already has a plan on the same cell. The item is consumed either way.
    /// Afterwards, if there are plans, every plan's day is advanced by today (summed as floats, then truncated).
    pub fn plan_growth(&self) {
        self.growth_plans.borrow_mut().clear();
        // l168: map<GrowthDeveloperInterface*, __wrap_iter<GrowthItem const*>>: key = address,
        // value = index into the developer's growth list.
        let mut cursor: BTreeMap<usize, usize> = BTreeMap::new();
        let devs = self.developer_list();
        let f1a8 = self.weight_bonus_1a8();
        // l168.f48: total weight; v5: total item count.
        let mut total: u32 = 0;
        let mut items: u32 = 0;
        for d in &devs {
            let active = cvttss2si(Self::active_demand(&**d));
            if active >= 6 {
                total = (f1a8.cast_unsigned()).wrapping_add(total.wrapping_add(active.cast_unsigned()));
            }
            // GetGrowthList twice: (end - begin) / 12, then begin.
            let n = d.get_growth_list().len().trunc::<u32>();
            let _begin = d.get_growth_list();
            cursor.insert(rc_addr(d), 0);
            items = n.wrapping_add(items);
        }
        if self.plan_count_198.get() == 0 {
            self.plan_count_198.set(items);
        }
        let today = Self::today();
        // v23: plans made.
        let mut count: u32 = 0;
        loop {
            let mut r = with_s_random(|g| g.random_uint32_uniform(total)).cast_signed();
            for d in &devs {
                let active_now = cvttss2si(Self::active_demand(&**d));
                if active_now < 6 {
                    continue;
                }
                let weight = active_now.wrapping_add(f1a8);
                if r >= weight {
                    r = r.wrapping_sub(weight);
                    continue;
                }
                let list = d.get_growth_list();
                let key = rc_addr(d);
                let idx = *cursor.entry(key).or_insert(0);
                if idx != list.len() {
                    let it = &list[idx];
                    let (x, z, level) = (it.x, it.z, it.flag);
                    let profile = GrowthProfile {
                        developer: Some(d.clone()),
                        value_8: x,
                        density_type: z,
                        min_level: level.trunc::<u8>(),
                    };
                    let found = self.growth_profiles.borrow().get(&GrowthKey(profile)).copied();
                    // v39: not in the map, or its day is at least `plan_count_198` days old.
                    let is_new = match found {
                        None => true,
                        Some(day) => today.wrapping_sub(day) >= self.plan_count_198.get(),
                    };
                    if is_new {
                        let planned: Vec<(Rc<dyn GrowthDeveloperInterface>, i32, i32)> = self
                            .growth_plans
                            .borrow()
                            .iter()
                            .map(|p| {
                                (
                                    p.developer.clone().expect("plan without a developer (the original crashes)"),
                                    p.x,
                                    p.z,
                                )
                            })
                            .collect();
                        let dup = planned.iter().any(|(pd, px, pz)| {
                            let is_dup = pd.get_purpose();
                            let same_cell = d.get_purpose();
                            is_dup == same_cell && *px == x && *pz == z
                        });
                        if !dup {
                            self.growth_plans.borrow_mut().push(Plan {
                                day: count,
                                x,
                                z,
                                developer: Some(d.clone()),
                                growth_flags: level.trunc::<u8>(),
                            });
                            count = count.wrapping_add(1);
                        }
                    }
                    // ++iterator (L100150569).
                    cursor.insert(key, idx + 1);
                }
                break;
            }
            // Only developers that can still be picked keep the loop going: a non-positive weight is never selected.
            let again = devs.iter().any(|d| {
                let active = cvttss2si(Self::active_demand(&**d));
                if active >= 6 && active.wrapping_add(f1a8) > 0 {
                    let idx = *cursor.entry(rc_addr(d)).or_insert(0);
                    idx != d.get_growth_list().len()
                } else {
                    false
                }
            });
            if !again {
                break;
            }
        }
        if (count.cast_signed()) > 0 {
            for p in self.growth_plans.borrow_mut().iter_mut() {
                // (long)((float)day + (float)today), stored in 32 bits.
                p.day = ((p.day.to_f32_lossy() + today.to_f32_lossy()).trunc_sat::<i64>()).trunc::<u32>();
            }
        }
        // Sets the plan counter to the number of plans made, always, after the day adjustment.
        self.plan_count_198.set(count);
    }

    /// Like `PlanGrowth`, but over the decline lists of developers whose purpose is not 5. A developer's weight is the weight tunable minus its demand, used when the truncated demand is -21 or lower.
    /// A picked developer with items left gets a plan with its extra field set to 0, and its iterator advances. There is no recent-tract or duplicate check.
    pub fn plan_decline(&self) {
        self.decline_plans.borrow_mut().clear();
        let mut cursor: BTreeMap<usize, usize> = BTreeMap::new();
        let devs = self.developer_list();
        let f1a8 = self.weight_bonus_1a8();
        let mut total: i32 = 0;
        for d in &devs {
            if d.get_purpose() != 5 {
                let demand = cvttss2si(Self::active_demand(&**d));
                if demand <= -21 {
                    total = total.wrapping_sub(demand).wrapping_add(f1a8);
                }
                let _begin = d.get_decline_list();
                cursor.insert(rc_addr(d), 0);
            }
        }
        let today = Self::today();
        // l120.f3c: plans made.
        let mut count: i32 = 0;
        loop {
            let mut r = with_s_random(|g| g.random_uint32_uniform(total.cast_unsigned())).cast_signed();
            for d in &devs {
                if d.get_purpose() == 5 {
                    continue;
                }
                let demand_now = cvttss2si(Self::active_demand(&**d));
                if demand_now > -21 {
                    continue;
                }
                let weight = f1a8.wrapping_sub(demand_now);
                if r >= weight {
                    r = r.wrapping_sub(weight);
                    continue;
                }
                let list = d.get_decline_list();
                let key = rc_addr(d);
                let idx = *cursor.entry(key).or_insert(0);
                if idx != list.len() {
                    let it = &list[idx];
                    self.decline_plans.borrow_mut().push(Plan {
                        day: count.cast_unsigned(),
                        x: it.x,
                        z: it.z,
                        developer: Some(d.clone()),
                        growth_flags: 0,
                    });
                    count = count.wrapping_add(1);
                    cursor.insert(key, idx + 1);
                }
                break;
            }
            // Only developers that can still be picked keep the loop going: a non-positive weight is never selected.
            let again = devs.iter().any(|d| {
                let demand = cvttss2si(Self::active_demand(&**d));
                d.get_purpose() != 5 && demand <= -21 && f1a8.wrapping_sub(demand) > 0 && {
                    let idx = *cursor.entry(rc_addr(d)).or_insert(0);
                    idx != d.get_decline_list().len()
                }
            });
            if !again {
                break;
            }
        }
        if count > 0 {
            for p in self.decline_plans.borrow_mut().iter_mut() {
                p.day = ((p.day.to_f32_lossy() + today.to_f32_lossy()).trunc_sat::<i64>()).trunc::<u32>();
            }
        }
    }

    /// Zones 3 and 6 to 9 accept any growth stage. Zones 1 and 4 accept a stage below 4, zones 2 and 5 a stage below 7 (signed comparison). Other zones accept none. `self` is unused.
    pub fn growth_stage_fits_in_zone(&self, stage: i32, zone: u32) -> bool {
        if zone > 9 {
            return false;
        }
        if (968u32 >> zone) & 1 != 0 {
            return true;
        }
        if (18u32 >> zone) & 1 != 0 {
            return stage < 4;
        }
        if (36u32 >> zone) & 1 != 0 {
            return stage < 7;
        }
        false
    }

    /// Returns whether the building's zone equals the given zone. `self` is unused.
    pub fn building_fits_in_zone(&self, building_zone: u32, zone: u32) -> bool {
        Self::building_fits_in_zone_static(building_zone, zone)
    }

    /// Static form of the zone-fit check that takes no simulator. The max-capacity update calls it with just the two zone values.
    pub fn building_fits_in_zone_static(building_zone: u32, zone: u32) -> bool {
        if building_zone == zone {
            return true;
        }
        match zone {
            11 | 12 | 15 => building_zone == 0,
            2 => building_zone == 1,
            3 => building_zone.wrapping_sub(1) < 2,
            5 => building_zone == 4,
            6 => (building_zone | 1) == 5,
            9 => building_zone == 8,
            _ => false,
        }
    }

    /// Converts a float rectangle to integer cell coordinates: each coordinate is multiplied by 0.0625 and truncated. Minimums are clamped to 0 and maximums to 115 and 119 (116 and 120 cells, less one).
    pub fn get_standard_city_cell_area(&self, r: &GridRect<f32>, out: &mut GridRect<i32>) {
        let x1_cell = cvttss2si(r.x1 * 0.0625);
        out.x1 = x1_cell;
        let y1_cell = cvttss2si(r.y1 * 0.0625);
        out.y1 = y1_cell;
        let x2_cell = cvttss2si(r.x2 * 0.0625);
        out.x2 = x2_cell;
        let y2_cell = cvttss2si(0.0625 * r.y2);
        out.y2 = y2_cell;
        if x1_cell < 0 {
            out.x1 = 0;
        }
        if y1_cell < 0 {
            out.y1 = 0;
        }
        if self.cell_count_x() <= x2_cell {
            out.x2 = self.cell_count_x().wrapping_sub(1);
        }
        if self.cell_count_z() <= y2_cell {
            out.y2 = self.cell_count_z().wrapping_sub(1);
        }
    }

    /// Loads the exemplar of the building type (the given type, or the type from `GetBuildingType` when 0) and makes it the occupant's default exemplar. If the size property is present, the bounding box is set from the origin to the size value. Always returns true.
    pub fn load_building_properties(&self, bo: &dyn BuildingOccupantInterface, building_type: u32) -> bool {
        let occ = bo.as_occupant();
        // AsPropertyHolder (slot 6): called, result unused.
        let eph = occ.as_property_holder().and_then(|h| h.as_exemplar_property_holder());
        let ty = if building_type == 0 { bo.get_building_type().cast_unsigned() } else { building_type };
        if let Some(key) = BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().get(&ty).copied()) {
            let rm = self.rm.borrow().clone().expect("+0x40 spRM null (the original crashes)");
            if let Some(ex) = rm_get_exemplar(&*rm, &key) {
                eph.as_ref()
                    .expect("cISCExemplarPropertyHolder null (the original crashes)")
                    .set_default_exemplar(Some(&ex));
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                if let Some(p) = h.get_property(PROP_OCCUPANT_SIZE) {
                    let zero = [0f32; 3];
                    let var = p.get_property_value();
                    let s = var.float32_values();
                    // The count is not checked: a short array reads as 0.
                    let s0 = s.first().copied().unwrap_or_default();
                    let s1 = s.get(1).copied().unwrap_or_default();
                    let s2 = s.get(2).copied().unwrap_or_default();
                    let size = [s0, s1, s2];
                    bo.set_bounding_box(&zero, &size);
                }
            }
        }
        true
    }

    /// Looks up the building's exemplar through the resource manager; returns false if it is absent. Otherwise records the key in the building exemplar map under its instance id, loads the building's properties, and returns true.
    pub fn add_building_data(key: &PersistResourceKey) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
        else {
            return false;
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)");
        let ty = key.instance_id;
        BUILDING_EXEMPLAR_KEY_MAP.with(|m| {
            *m.borrow_mut().get_or_insert_with(ty, || PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }) =
                *key;
        });
        Self::load_building_properties_static(&h, ty, true);
        true
    }

    /// Callback for static initialisation: depending on the exemplar's type (property 0x10), 21 adds lot retaining wall data, 17 adds foundation data, and 2 adds building data. Other types are ignored.
    pub fn init_static_data_from_exemplar(key: &PersistResourceKey, _data: *mut c_void) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
        else {
            return;
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)");
        let mut t: u32 = 0;
        if prop_u32(h.as_ref(), PROP_EXEMPLAR_TYPE_R_O0_12, &mut t) {
            match t {
                21 => {
                    Self::add_lot_retaining_wall_data(key);
                }
                17 => {
                    Self::add_foundation_data(key);
                }
                2 => {
                    Self::add_building_data(key);
                }
                _ => {}
            }
        }
    }

    /// Runs once. Registers a shutdown callback, then loads static data from every exemplar of type 0x6534284a in enumeration order. Finally posts the building types updated message and recalculates max capacity. Returns true.
    pub fn static_init(_data: *mut c_void) -> bool {
        if STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        ctx().sc4().register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        if let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots()
            && let Some(keys) = rm.get_available_resource_list_for_type(EXEMPLAR_RESOURCE_TYPE_R_O0_12)
        {
            for k in &keys {
                Self::init_static_data_from_exemplar(k, std::ptr::null_mut());
            }
        }
        Self::post_building_types_updated_message();
        Self::calculate_max_capacity_static();
        true
    }

    /// Callback for dynamic initialisation: an exemplar whose type (property 0x10) is 4 is passed to [`Self::create_developer`].
    pub fn init_dynamic_data_from_exemplar(&self, key: &PersistResourceKey) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
        else {
            return;
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)");
        let mut t: u32 = 0;
        if prop_u32(h.as_ref(), PROP_EXEMPLAR_TYPE_R_O0_12, &mut t) && t == 4 {
            self.create_developer(&h);
        }
    }

    /// Grows buildings when `flag_1c8` is clear, otherwise runs the growth plan. Then runs the decline plan.
    /// A profiling timer is started around this, but nothing reads its value. Its start is a clock read ([`crate::land_value_simulator::idle_rz_timer_start`]).
    pub fn do_daily_simulation(&self) {
        crate::land_value_simulator::idle_rz_timer_start();
        if self.flag_1c8() == 0 {
            self.grow();
        } else {
            self.execute_growth_plan();
        }
        self.execute_decline_plan();
    }

    /// Stores the foundation exemplar's key in the foundation map under its instance id, after fetching the exemplar as a property holder (result unused). Always returns false.
    pub fn add_foundation_data(key: &PersistResourceKey) -> bool {
        Self::add_key_data(key, &FOUNDATION_KEY_MAP)
    }

    /// Same as adding foundation data, but stores the key in the lot retaining wall map.
    pub fn add_lot_retaining_wall_data(key: &PersistResourceKey) -> bool {
        Self::add_key_data(key, &LOT_RETAINING_WALL_KEY_MAP)
    }

    fn add_key_data(
        key: &PersistResourceKey,
        map: &'static std::thread::LocalKey<RefCell<UnorderedMap<u32, PersistResourceKey>>>,
    ) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
        else {
            return false;
        };
        let _ = ex.as_isc_property_holder();
        map.with(|m| {
            *m.borrow_mut().get_or_insert_with(key.instance_id, || PersistResourceKey {
                type_id: 0,
                group_id: 0,
                instance_id: 0,
            }) = *key;
        });
        false
    }

    pub fn get_developer_type_static(p: BuildingOccupant_PurposeType, w: BuildingOccupant_WealthType) -> DeveloperType {
        let w = w.0;
        let t = match p.0 {
            1 if w.wrapping_sub(1) < 3 => (w.wrapping_sub(1) << 4) + 0x1010,
            2 if w.wrapping_sub(1) < 3 => (w.wrapping_sub(1) << 4) + 0x3110,
            3 => {
                let wealth_code = if w == 3 { 0x3330 } else { 0 };
                if w == 2 { 0x3320 } else { wealth_code }
            }
            5 => 0x4100,
            6 => 0x4200,
            7 => 0x4300,
            8 => 0x4400,
            _ => 0,
        };
        BuildingDevelopmentSimulator_DeveloperType(t)
    }

    /// Clears the category flags word, then sets bit i for each id in the category-id list 0xaa1dd396 that equals the property id for bit i (i below 31).
    /// The profile here has no field for this word yet, so the caller passes it in as `flags`. The caller will pass the profile field once the struct has it.
    pub fn set_building_category_flags(flags: &mut u32, holder: Option<&dyn PropertyHolderInterface>) {
        *flags = 0;
        let mut ids: Vec<u32> = Vec::new();
        if prop_u32s(holder, PROP_BUILDING_CATEGORIES, &mut ids) {
            for id in &ids {
                for (i, k) in K_PROPERTY_ID_FOR_CATEGORY_BIT.iter().enumerate() {
                    if *k == *id {
                        *flags |= 1 << i;
                    }
                }
            }
        }
    }

    pub fn get_wealth_static(t: DeveloperType) -> BuildingOccupant_WealthType {
        let w = match t.0 {
            0x1010 | 0x3110 | 0x4100 => 1,
            0x1020 | 0x3120 | 0x3320 | 0x4200 | 0x4300 => 2,
            0x1030 | 0x3130 | 0x3330 | 0x4400 => 3,
            _ => 0,
        };
        BuildingOccupant_WealthType(w)
    }

    /// Records the tract (x, z) as marked for this developer type.
    pub fn mark_tract(&self, t: DeveloperType, x: i32, z: i32) {
        GROWTH_MARKS.with(|m| {
            m.borrow_mut().entry(t.0).or_default().insert((x, z));
        });
    }

    /// Returns true when the tract (x, z) has not been marked for the developer currently being checked. The developer's mark set is created empty on first access.
    pub fn is_tract_unmarked(item: &GrowthDeveloper_GrowthItem) -> bool {
        let dev = IS_TRACT_UNMARKED_CURRENT_DEVELOPER.with(std::cell::Cell::get);
        GROWTH_MARKS.with(|m| !m.borrow_mut().entry(dev).or_default().contains(&(item.x, item.z)))
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-29: CreateDeveloper, DoIdle, DoBuildingChanged, Grow, IsSuitableForConstruction,
// LoadBuildingProperties(cISCPropertyHolder*, unsigned int, bool), GetDeveloperType, GetWealth.
// ---------------------------------------------------------------------------------------------

/// The developer type is read from property 33 (0x21) of the property holder.
pub const PROP_DEVELOPER_TYPE: u32 = 0x21;
/// The advisor (id 0x17) fetched from the city's advisor system when a building's stage changes.
pub const STAGE_ADVISOR_ID: i32 = 0x17;
/// Class id of the advice subject created on a building stage change. It is requested through its interface.
pub const CLSID_ADVICE_SUBJECT: u32 = 0x6a26_d049;
pub const IID_ADVICE_SUBJECT: u32 = 0x6a26_d050;
/// Event id pushed to the advisor when a building stage goes up.
pub const EVENT_BUILDING_STAGE_UP: i32 = 0x4a64_a9cc;
/// Time slice for growth: 3 ms, scaled to clock cycles.
pub const GROW_SLICE_MS: f32 = 3.0;

/// Property id of the exemplar name, read as a string when loading building properties.
pub const PROP_EXEMPLAR_NAME: u32 = 0x20;
pub const PROP_USER_VISIBLE_NAME_KEY: u32 = 0x8a41_6a99;
pub const PROP_ITEM_NAME: u32 = 0x899a_fbad;
pub const PROP_WEALTH: u32 = 0x2781_2832;
pub const PROP_PURPOSE: u32 = 0x2781_2833;
pub const PROP_CAPACITY_SATISFIED: u32 = 0x2781_2834;
pub const PROP_PROFILE_F28: u32 = 0x2781_2836;
pub const PROP_PROFILE_FA: u32 = 0x499a_fa38;
pub const PROP_PROFILE_F40: u32 = 0x49ca_c341;
pub const PROP_BUILDING_FAMILIES: u32 = 0x2781_2870;
/// Name stored for a building whose exemplar has none: the string "Building".
pub const DEFAULT_BUILDING_NAME: &str = "Building";

/// Tail fields of the building profile (bytes 0x28 to 0x50). The Rust profile struct does not hold them, so they are kept beside the profile map in `M_BUILDING_PROFILE_EXT`, keyed by the same building type.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildingProfileExt {
    /// The bool value of property 0x27812836 (0 without it).
    pub flag_28: u8,
    /// The building category flags, as set when the profile is loaded.
    pub category_flags: u32,
    /// The `OccupantSize` floats (property 0x27812810), stored as their bit patterns; 0 without it.
    pub occupant_size_bits: [u32; 3],
    /// The 64-bit value of property 0x49cac341; 0 without it.
    pub value_40: i64,
    /// The summed cost of the budget items the budget simulator reports for the holder.
    pub budget_item_cost_sum: i64,
}

thread_local! {
    /// The trailing fields of the building profile map entries (see [`BuildingProfileExt`]).
    pub static BUILDING_PROFILE_EXT: RefCell<UnorderedMap<u32, BuildingProfileExt>> = RefCell::new(UnorderedMap::new());
}

/// Timer history used by Grow: interval 1024, trend 0.
pub static TIMER_HISTORY_GROW: crate::land_value_simulator::TimerHistory = crate::land_value_simulator::TimerHistory {
    interval: std::sync::atomic::AtomicI32::new(1024),
    trend: std::sync::atomic::AtomicI32::new(0),
};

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

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// Drops the dynamic limit timer at the end of Grow. The implementation is shared with the land value simulator ([`crate::land_value_simulator`]) and compares the timer's count with its history.
fn dynamic_limit_timer_drop(t: &mut crate::land_value_simulator::DynamicLimitTimer) {
    crate::land_value_simulator::dynamic_limit_timer_drop(t);
}

/// The COM()->GetClassObject(0x6a26d049, 0x6a26d050) of `DoBuildingChanged`: a new
/// AdviceSubject (av_advisors), `AddRef`'d by the Rc.
fn new_advice_subject() -> Rc<dyn AdviceSubjectInterface> {
    ::av_advisors::advice_subject::AdviceSubject::new() as Rc<dyn AdviceSubjectInterface>
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, long long&).
fn prop_i64_rc(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<i64> {
    prop_i64(Some(h.as_ref()), id)
}

impl BuildingDevelopmentSimulator {
    /// Creates a developer from the holder's developer type (property 33; 0 means none). If a developer already exists for that type it is re-initialised from the holder. Otherwise a new developer is created, reference-counted, initialised from the holder, and stored under its type. Either way today's day number from the simulation date is recorded for that type.
    pub fn create_developer(&self, holder: &Rc<dyn PropertyHolderInterface>) {
        let mut t: u32 = 0;
        prop_u32(holder.as_ref(), PROP_DEVELOPER_TYPE, &mut t);
        if t == 0 {
            return;
        }
        let existing = self.developers.borrow().get(&t).cloned();
        if let Some(Some(d)) = existing {
            d.init(Some(holder));
        } else {
            // Stamped with its creation serial, as the class factories stamp theirs: the simulator
            // walks its agent sets in object creation order.
            let made = framework::libcxx::create_stamped(crate::growth_developer::GrowthDeveloper::new);
            let d = made as Rc<dyn GrowthDeveloperInterface>;
            framework::refcount::add_ref(&*d); // Takes a reference on the newly created developer.
            d.init(Some(holder));
            self.developers.borrow_mut().insert(t, Some(d));
        }
        let today = Self::today();
        self.last_build_day_mut().insert(BuildingDevelopmentSimulator_DeveloperType(t), today);
    }

    /// Idle step: a state machine (states 0 to 4) that advances one step per call.
    /// The time argument is not read.
    /// State 1 points the iterator at the first developer and moves to state 2, then continues into state 2.
    /// State 2 scans developers from the iterator and returns at the first whose map update is not finished.
    /// When none remain, it moves to state 3. State 3 plans growth if `flag_1c8` is set, then moves to state 4.
    /// State 4 plans decline and returns to state 0. Other states do nothing.
    /// The iterator is the key of the node (none means the end).
    pub fn do_idle(&self, _ms: u32) {
        match self.monthly_state() {
            1 => {
                let first = self.developers.borrow().keys().next().copied();
                self.set_idle_developer_key(first);
                self.set_monthly_state(2);
                if !self.walk_map_updates() {
                    return;
                }
                self.set_monthly_state(3);
            }
            2 => {
                if !self.walk_map_updates() {
                    return;
                }
                self.set_monthly_state(3);
            }
            3 => {}
            4 => {
                self.plan_decline();
                self.set_monthly_state(0);
                return;
            }
            _ => return,
        }
        if self.flag_1c8() != 0 {
            self.plan_growth();
        }
        self.set_monthly_state(4);
    }

    /// The loop: false when a developer's map is not updated yet (the iterator stays on it).
    fn walk_map_updates(&self) -> bool {
        loop {
            let Some(k) = self.idle_developer_key() else { return true };
            // A missing or null developer has no map update to wait for.
            let d = self.developers.borrow().get(&k).cloned().flatten();
            if d.is_some_and(|d| !d.is_map_update_finished()) {
                return false;
            }
            // ++iterator: the in-order successor.
            let next = self
                .developers
                .borrow()
                .range((std::ops::Bound::Excluded(k), std::ops::Bound::Unbounded))
                .next()
                .map(|(k, _)| *k);
            self.set_idle_developer_key(next);
        }
    }

    /// Records a building change on a lot. The lot's building profile gives the cell value `wealth + purpose * 4 + 1`, or 0 when `added` is false. That value is written over the lot's bounding rectangle (rows x1 to x2, columns y1 to y2) in the building map's grid.
    /// Then, only for an added building whose profile has a purpose and matching wealth, and that has a lot configuration and a building: if the configuration's growth stage is higher than the stored stage for the developer type, the new stage is stored. An advice subject is then created at the building's cell position (position divided by cell width), tied to the lot, with data `stage << 24 | type`. The city's advisor receives the stage-up event without the subject, and the subject is released.
    pub fn do_building_changed(&self, lot: &Rc<dyn LotInterface>, wealth: BuildingOccupant_WealthType, added: bool) {
        let ty = lot.get_building_type(false).cast_unsigned();
        let profile = BUILDING_PROFILE_MAP.with(|m| {
            m.borrow_mut().get_or_insert_with(ty, || Rc::new(BuildingOccupant_BuildingProfile::default())).clone()
        });
        let mut rect = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut rect);
        // leal 0x1(%r12,%rax,4): the byte of 1 + wealth + purpose * 4.
        let v: u8 = if added {
            wealth.0.wrapping_add(profile.purpose.wrapping_mul(4)).wrapping_add(1).trunc::<u8>()
        } else {
            0
        };
        // Without a building map there is nothing to paint.
        let map = self.building_map.borrow().clone();
        let data = map.as_ref().map(|m| m.get_grid_data());
        if let (Some(data), true) = (data, rect.x1 <= rect.x2) {
            let mut x = i64::from(rect.x1);
            loop {
                if rect.y1 <= rect.y2 {
                    let mut z = i64::from(rect.y1);
                    loop {
                        {
                            data[x.wrap::<usize>()][z.wrap::<usize>()].set(v);
                        }
                        let cont = z < i64::from(rect.y2);
                        z += 1;
                        if !cont {
                            break;
                        }
                    }
                }
                let cont = x < i64::from(rect.x2);
                x += 1;
                if !cont {
                    break;
                }
            }
        }
        if !added || profile.purpose == 0 || profile.wealth != wealth.0 {
            return;
        }
        let lc = lot.get_lot_configuration();
        let building = lot.get_building();
        let (Some(lc), Some(building)) = (lc, building) else { return };
        let dev_type = Self::get_developer_type_static(
            BuildingOccupant_PurposeType(profile.purpose),
            BuildingOccupant_WealthType(profile.wealth),
        );
        let stage = lc.get_growth_stage().trunc::<u8>();
        {
            let mut a0 = self.map_a0_mut();
            let cur = a0.entry(dev_type).or_insert(0);
            if stage <= *cur {
                return;
            }
            *cur = stage;
        }
        let mut pos = [0f32; 3];
        building.as_occupant().get_position(&mut pos);
        let city = ctx().city();
        let advisor = city
            .get_advisor_system()
            .expect("GetAdvisorSystem null (the original crashes)")
            .get_advisor(STAGE_ADVISOR_ID)
            .expect("GetAdvisor(0x17) null (the original crashes)");
        let subject = new_advice_subject();
        let x = pos[0];
        let wx = city.cell_width_x();
        let z = pos[2];
        let wz = city.cell_width_z();
        subject.set_location(x / wx, z / wz);
        let unk: Rc<dyn Object> = lot.clone();
        subject.set_object(Some(&unk));
        subject.set_data1((u32::from(stage) << 24) | dev_type.0);
        advisor.push_event(EVENT_BUILDING_STAGE_UP, None);
        drop(subject);
    }

    /// Grows developments within a 3 ms time budget, using a dynamic limit timer whose deadline is now plus that budget. It works on a local copy of the developers.
    /// Each pass reads the clock only when the pass counter's low 10 bits are zero, and stops once the deadline has passed. The total weight is the sum over the copy of each developer's truncated active demand, plus a fixed extra term when demand is 6 or more. A uniform random value up to that total picks the first developer whose weight exceeds what is left.
    /// For the chosen developer, its subtype is read. If it has valid growth lists, the first tract in its list not yet marked for that subtype is used. If every tract is marked, the subtype's marks are cleared and the first item is used. With an item, the tract is marked, the developer's Grow is called with the tract's position and item, and when that returns a positive result the subtype's day is set to today. The subtype is then removed from the local copy. A pass that picks nobody repeats until the deadline. Finally the timer is dropped.
    pub fn grow(&self) {
        let history = &TIMER_HISTORY_GROW;
        let now = mach_absolute_time();
        let budget = millisecs_to_cycles_coeff() * GROW_SLICE_MS;
        let add = if budget >= 9.223_372e18f32 {
            (cvtt64(budget - 9.223_372e18f32).cast_unsigned()) ^ 0x8000_0000_0000_0000
        } else {
            cvtt64(budget).cast_unsigned()
        };
        let mut timer = crate::land_value_simulator::DynamicLimitTimer {
            deadline: now.wrapping_add(add),
            count: 0,
            interval: history.interval.load(std::sync::atomic::Ordering::Relaxed),
            timed_out: false,
            history,
        };
        // A local copy of the developers (same keys, same order).
        let mut local: BTreeMap<u32, Option<Rc<dyn GrowthDeveloperInterface>>> = self.developers.borrow().clone();
        while !local.is_empty() {
            timer.count = timer.count.wrapping_add(timer.interval);
            if timer.count.trunc::<u16>().trailing_zeros() >= 10
                && (timer.deadline.wrapping_sub(mach_absolute_time()).cast_signed()) < 0
            {
                timer.timed_out = true;
                break;
            }
            if timer.timed_out {
                break;
            }
            let devs: Vec<Rc<dyn GrowthDeveloperInterface>> = local.values().filter_map(Clone::clone).collect();
            let mut total: i32 = 0;
            for d in &devs {
                let v = cvttss2si(Self::active_demand(&**d));
                if v >= 6 {
                    total = total.wrapping_add(v).wrapping_add(self.weight_bonus_1a8());
                }
            }
            let mut r = with_s_random(|g| g.random_uint32_uniform(total.cast_unsigned())).cast_signed();
            let mut picked: Option<Rc<dyn GrowthDeveloperInterface>> = None;
            for d in &devs {
                let v = cvttss2si(Self::active_demand(&**d));
                if v < 6 {
                    continue;
                }
                let w = v.wrapping_add(self.weight_bonus_1a8());
                // subl %eax, %r12d; jl: the signed compare of the old value.
                let old = r;
                r = r.wrapping_sub(w);
                if old < w {
                    picked = Some(d.clone());
                    break;
                }
            }
            let Some(d) = picked else { continue };
            let sub = d.get_sub_type().cast_unsigned();
            if d.growth_and_decline_lists_are_valid() {
                let list = d.get_growth_list();
                IS_TRACT_UNMARKED_CURRENT_DEVELOPER.with(|c| c.set(sub));
                let mut idx = list.iter().position(Self::is_tract_unmarked).unwrap_or(list.len());
                if idx == list.len() {
                    GROWTH_MARKS.with(|m| m.borrow_mut().entry(sub).or_default().clear());
                    idx = 0;
                }
                if idx != list.len() {
                    let it = &list[idx];
                    self.mark_tract(BuildingDevelopmentSimulator_DeveloperType(sub), it.x, it.z);
                    let profile = GrowthProfile {
                        developer: Some(d.clone()),
                        value_8: it.x,
                        density_type: it.z,
                        min_level: it.flag.trunc::<u8>(),
                    };
                    let mut outcomes: Vec<TractDeveloper_Outcome> = Vec::new();
                    let mut flag = false;
                    let tract = self.tract_developer.borrow().clone().expect("+0xd0 null (the original crashes)");
                    let r = tract.grow(&profile, &mut outcomes, &mut flag);
                    if r > 0 {
                        let today = Self::today();
                        self.last_build_day_mut().insert(BuildingDevelopmentSimulator_DeveloperType(sub), today);
                    }
                }
            }
            local.remove(&sub);
        }
        dynamic_limit_timer_drop(&mut timer);
    }

    /// Builds a building profile from the holder's properties: exemplar name (default "Building"),
    /// building name (from the string property, else another name property, else "Building"),
    /// wealth (values of 4 or more are stored as 0), purpose, capacity pairs per developer type
    /// (a map, with an entry for the static lookup's developer type inserted as 0 in the local
    /// map), a bool flag, the category flags word, the occupant size floats, a 64-bit value (0 if
    /// missing), and the summed cost of the budget items.
    /// Without `reload`, the type is first removed from the name, exemplar and profile maps and from every family list.
    /// The two names are then stored, the profile is stored under the type, and the tail fields go to `M_BUILDING_PROFILE_EXT`.
    /// The type is added to each family; families are created empty, and a type already present is not repeated.
    /// Unlike the original game, no warning is built for a bad wealth value. The map holds Rc profiles,
    /// so an existing entry is replaced by a new Rc, and a holder of the old Rc keeps the old values.
    /// Only the first three size floats are kept. A failed read of the wealth or purpose gives 0.
    pub fn load_building_properties_static(holder: &Rc<dyn PropertyHolderInterface>, building_type: u32, reload: bool) {
        let h = holder.as_ref();
        let mut profile = BuildingOccupant_BuildingProfile::default();
        let mut ext = BuildingProfileExt::default();
        // The 16-bit `capacity` and the byte `fa` of the local profile.
        let mut capacity: u16 = 0;
        let mut fa: u8;
        let mut building_name = EngineString::new();
        let mut exemplar_name = EngineString::new();
        match h.get_property(PROP_EXEMPLAR_NAME) {
            None => exemplar_name = EngineString::from_str(DEFAULT_BUILDING_NAME),
            Some(p) => p.get_property_value().get_val_string(&mut exemplar_name),
        }
        if !::av_lib::sl_string::load_exemplar_string_from_holder(
            &mut building_name,
            Some(holder),
            PROP_USER_VISIBLE_NAME_KEY,
            None,
        ) {
            match h.get_property(PROP_ITEM_NAME) {
                None => building_name = EngineString::from_str(DEFAULT_BUILDING_NAME),
                Some(p) => p.get_property_value().get_val_string(&mut building_name),
            }
        }
        let wealth: u32 = match h.get_property(PROP_WEALTH) {
            None => 0,
            Some(p) => {
                let mut b: u8 = 0;
                p.get_property_value().get_val_uint8(&mut b);
                u32::from(b)
            }
        };
        // >= 4: the original Sprintf's the warning into a temporary and stores 0.
        profile.wealth = if wealth >= 4 { 0 } else { wealth };
        profile.purpose = match h.get_property(PROP_PURPOSE) {
            None => 0,
            Some(p) => {
                let mut b: u8 = 0;
                p.get_property_value().get_val_uint8(&mut b);
                u32::from(b)
            }
        };
        if let Some(p) = h.get_property(PROP_CAPACITY_SATISFIED) {
            let var = p.get_property_value();
            let n = var.get_count();
            let src = var.uint32_values();
            let mut local: BTreeMap<u32, u16> = BTreeMap::new();
            let mut i: u64 = 0;
            while u64::from(n) > i {
                // The second element of the pair is not checked: with an odd count it reads as 0.
                let k = src.get(i.wrap::<usize>()).copied().unwrap_or_default();
                let v = src.get(i.wrap::<usize>() + 1).copied().unwrap_or_default();
                local.insert(k, v.trunc::<u16>());
                i += 2;
            }
            profile.lookup_maps.push(local.clone());
            let t = Self::get_developer_type_static(
                BuildingOccupant_PurposeType(profile.purpose),
                BuildingOccupant_WealthType(profile.wealth),
            );
            capacity = *local.entry(t.0).or_insert(0);
        }
        if let Some(p) = h.get_property(PROP_PROFILE_F28) {
            ext.flag_28 = u8::from(p.get_property_value().as_bool_2());
        }
        match h.get_property(PROP_PROFILE_FA) {
            None => fa = 30,
            Some(p) => {
                fa = 0;
                p.get_property_value().get_val_uint8(&mut fa);
            }
        }
        Self::set_building_category_flags(&mut ext.category_flags, Some(h));
        if let Some(p) = h.get_property(PROP_OCCUPANT_SIZE) {
            let var = p.get_property_value();
            let n = var.get_count() as usize;
            for (i, f) in var.float32_values().iter().take(n.min(3)).enumerate() {
                ext.occupant_size_bits[i] = f.to_bits();
            }
        }
        ext.value_40 = prop_i64_rc(holder, PROP_PROFILE_F40).unwrap_or(0);
        ext.budget_item_cost_sum = 0;
        let mut items: Vec<BudgetSimulator_BudgetItem> = Vec::new();
        ctx().budget_sim().get_budget_item_info(Some(holder), &mut items);
        for it in &items {
            ext.budget_item_cost_sum = ext.budget_item_cost_sum.wrapping_add(it.cost);
        }
        if !reload {
            BUILDING_NAME_MAP.with(|m| m.borrow_mut().remove(&building_type));
            EXEMPLAR_NAME_MAP.with(|m| m.borrow_mut().remove(&building_type));
            BUILDING_PROFILE_MAP.with(|m| m.borrow_mut().remove(&building_type));
            BUILDING_PROFILE_EXT.with(|m| m.borrow_mut().remove(&building_type));
            BUILDING_FAMILY_MAP.with(|m| {
                for (_, v) in m.borrow_mut().iter_mut() {
                    if let Some(i) = v.iter().position(|t| *t == building_type) {
                        v.remove(i);
                    }
                }
            });
        }
        BUILDING_NAME_MAP.with(|m| {
            *m.borrow_mut().get_or_insert_with(building_type, EngineString::new) =
                EngineString::from_str(building_name.as_str());
        });
        EXEMPLAR_NAME_MAP.with(|m| {
            *m.borrow_mut().get_or_insert_with(building_type, EngineString::new) =
                EngineString::from_str(exemplar_name.as_str());
        });
        BUILDING_PROFILE_MAP.with(|m| {
            let mut m = m.borrow_mut();
            let slot = m.get_or_insert_with(building_type, || Rc::new(BuildingOccupant_BuildingProfile::default()));
            let mut dst = (**slot).clone();
            // Copies the local profile into the destination: purpose, wealth, the 16-bit capacity
            // and the byte `fa`.
            dst.purpose = profile.purpose;
            dst.wealth = profile.wealth;
            dst.word_8 = (dst.word_8 & 0xff00_0000) | u32::from(capacity) | (u32::from(fa) << 16);
            dst.lookup_maps = profile.lookup_maps.clone();
            *slot = Rc::new(dst);
        });
        BUILDING_PROFILE_EXT
            .with(|m| *m.borrow_mut().get_or_insert_with(building_type, BuildingProfileExt::default) = ext);
        if let Some(p) = h.get_property(PROP_BUILDING_FAMILIES) {
            let var = p.get_property_value();
            for fam in var.uint32_values() {
                BUILDING_FAMILY_MAP.with(|m| {
                    let mut m = m.borrow_mut();
                    let v = m.get_or_insert_with(fam, Vec::new);
                    if !v.contains(&building_type) {
                        v.push(building_type);
                    }
                });
            }
        }
    }

    /// The trailing fields of the building profile for the type (see [`BuildingProfileExt`]).
    pub fn building_profile_ext(building_type: u32) -> Option<BuildingProfileExt> {
        BUILDING_PROFILE_EXT.with(|m| m.borrow().get(&building_type).copied())
    }
}

impl Object for BuildingDevelopmentSimulator {
    // Answers queries for the unknown interface and for the simulator's own, message target, second message target and serializable interfaces, each at its own pointer offset. Adds a reference on success. AddRef increments the count, and Release is handled by [`Self::release_impl`].
    // The count is handled here directly because the class is not in [`framework::refcount::COUNTED_CLASSES`].
    framework::interfaces! { BuildingDevelopmentSimulator {
        dyn Object,
        dyn MessageTarget2Interface,
        dyn BuildingDevelopmentSimulatorInterface,
        dyn Serializable,
        dyn av_win::rz::MessageTarget,
        struct BuildingDevelopmentSimulator,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.add_ref_impl(),
            framework::refcount::Op::Release => self.release_impl(),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

/// An interface ID that exists only in Avenue, for the concrete face of the simulator
/// (see its interface lookup); it is not in the original game.
/// The port's code that reads the class's own state (the original holds the concrete pointer) asks for it by `query`.
pub const IID_PORT_BUILDING_DEVELOPMENT_SIMULATOR: u32 = 0xffff_0d44;
impl framework::object::InterfaceId for BuildingDevelopmentSimulator {
    const IID: u32 = IID_PORT_BUILDING_DEVELOPMENT_SIMULATOR;
}
framework::role_slot!(BuildingDevelopmentSimulator);

impl av_win::rz::MessageTarget for BuildingDevelopmentSimulator {
    /// Message handler for the legacy message type. Always returns true.
    fn do_message(&self, _msg: &mut av_win::Message) -> bool {
        true
    }
}

impl Serializable for BuildingDevelopmentSimulator {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        return CLSID_BUILDING_DEVELOPMENT_SIMULATOR
    }
}

impl MessageTarget2Interface for BuildingDevelopmentSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

/// The object carried by the message: in the port both travel through `SetUnknown`
/// (as `civic_building_simulator.rs` and `demand_simulator.rs` read them).
fn msg_object<T: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    msg: &MessageRef,
) -> Option<Rc<T>> {
    framework::message2::take_unknown::<T>(&**msg)
}

/// `do_message_impl`: occupant messages (0x99ef1142/0x99ef1143) only track occupants without the
/// property 0x02924e9b (checked with a property lookup) that are in the groups 0x150a or 0x150b.
const SPECIAL_SKIP_PROPERTY: u32 = 0x0292_4e9b;
const SPECIAL_GROUPS: [u32; 2] = [0x150a, 0x150b];

impl BuildingDevelopmentSimulator {
    /// Handles a message and always returns true. Handled messages:
    /// - Cheat 0x230e27ac (read from data1): 0x491865e1 sets one flag, 0x08dad89a sets another,
    ///   and 0x6ab6a2d7 toggles a third.
    /// - 0x6695681a: `do_idle` with data3. 0x66956814: `do_idle` with data3, then the daily simulation.
    ///   0x66956810 and 0x66956816: the monthly simulation.
    /// - 0x99ef1142 and 0x99ef1143: for an occupant in group 0x150a or 0x150b without property 0x02924e9b.
    ///   0x99ef1142 adds it to the list (a cloned Rc). 0x99ef1143 removes the first entry.
    /// - 0xe8bda2e7: for a lot with a building, when the flag `(data1 & 0xfe) == 2` differs from
    ///   `(data2 & 0xfe) == 2`, calls the building-changed handler with the lot, data4 as wealth,
    ///   and the new flag.
    /// - 0x278e6003: terrain change. Builds a rectangle from the halves of data1 and data2: high halves
    ///   minus 1, with 0 staying 0, and low halves clamped to the grid limits (116 and 120). Calls the
    ///   terrain-changed handler with that rectangle and data4.
    /// - 0x0b99ae81 (place building): takes the building type from parameter 0 as u32, and floats from
    ///   parameters 1 and 2 as x and y, with z set to -1.0. Calls the add-occupant handler with these
    ///   and discards the result.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::Cheat(_) => match msg.get_data(1).trunc::<u32>() {
                0x4918_65e1 => self.set_cheat_ignore_plumbing_flag(1),
                0x08da_d89a => self.set_cheat_ignore_power_flag(1),
                0x6ab6_a2d7 => self.set_cheat_coffee_bar_flag(self.cheat_coffee_bar_flag() ^ 1),
                _ => {}
            },
            msg::Idle(_) => self.do_idle(msg.get_data(3).trunc::<u32>()),
            msg::Daily(_) => {
                self.do_idle(msg.get_data(3).trunc::<u32>());
                self.do_daily_simulation();
            }
            msg::IntervalBase(_) | msg::GraphsView(_) => self.do_monthly_simulation(),
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let occ = msg_object::<dyn OccupantInterface>(msg).expect("GetVoid1 null (the original crashes)");
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                if h.has_property(SPECIAL_SKIP_PROPERTY) {
                    return true;
                }
                if !occ.is_occupant_group(SPECIAL_GROUPS[0]) && !occ.is_occupant_group(SPECIAL_GROUPS[1]) {
                    return true;
                }
                let mut l = self.special_buildings.borrow_mut();
                if t == <msg::OccupantInserted as MessageId>::ID {
                    l.push(Some(occ));
                } else {
                    let a = Rc::as_ptr(&occ).cast::<()>();
                    if let Some(i) = l.iter().position(|o| o.as_ref().is_some_and(|o| Rc::as_ptr(o).cast::<()>() == a))
                    {
                        l.remove(i);
                    }
                }
            }
            msg::LotStateChanged(_) => {
                let Some(lot) = msg_object::<dyn LotInterface>(msg) else { return true };
                if lot.get_building_type(false) == 0 {
                    return true;
                }
                let d1 = msg.get_data(1) & 0xfe;
                let d2 = msg.get_data(2) & 0xfe;
                if (d1 == 2) == (d2 == 2) {
                    return true;
                }
                let wealth = BuildingOccupant_WealthType(msg.get_data(4).trunc::<u32>());
                self.do_building_changed(&lot, wealth, d2 == 2);
            }
            msg::TerrainEditA(_) => {
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                let mode = msg.get_data(4).trunc::<u32>();
                let (hx, hz) = (d1 >> 16, d2 >> 16);
                let mut r = GridRect::<i32> {
                    x1: hx.wrapping_sub(1).cast_signed(),
                    y1: hz.wrapping_sub(1).cast_signed(),
                    x2: (d1 & 0xffff).cast_signed(),
                    y2: (d2 & 0xffff).cast_signed(),
                };
                if hx == 0 {
                    r.x1 = 0;
                }
                if r.x2 >= self.cell_count_x() {
                    r.x2 = self.cell_count_x().wrapping_sub(1);
                }
                if hz == 0 {
                    r.y1 = 0;
                }
                if r.y2 >= self.cell_count_z() {
                    r.y2 = self.cell_count_z().wrapping_sub(1);
                }
                self.do_terrain_changed(&r, mode);
            }
            msg::Msg0b99ae81(_) => {
                let params =
                    msg_object::<dyn CommandParameterSetInterface>(msg).expect("GetVoid1 null (the original crashes)");
                let p = |i: u32| params.index(i).expect("operator[] null (the original crashes)");
                let ty = p(0).get_val_uint32_2();
                let p1 = p(1).get_val_float32_2();
                let p2 = p(2).get_val_float32_2();
                let mut pos = [p1, p2, -1.0f32];
                let _ = BuildingDevelopmentSimulatorInterface::add_new_building_occupant_at(self, ty, &mut pos, 2);
            }
            _ => {}
        });
        true
    }
}

impl BuildingDevelopmentSimulatorInterface for BuildingDevelopmentSimulator {
    /// Initialises the simulator by delegating to [`BuildingDevelopmentSimulator::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Checks that the building type is valid and that no occupant of type `0x278128a0` already sits in the cell at (x, z).
    fn location_is_ok_for_new_building(&self, building_type: u32, x: f32, z: f32) -> bool {
        // Virtual slot 14 on this.
        if !self.is_building_type_valid(building_type) {
            return false;
        }
        // l56: the cell PositionToCell writes.
        let (mut cx, mut cz) = (0i32, 0i32);
        let city = self.city.borrow().clone().expect("+0x30 city null (the original crashes)");
        city.position_to_cell(x, z, &mut cx, &mut cz);
        let om = self.occupant_manager.borrow().clone().expect("+0x38 null (the original crashes)");
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        om.get_first_occupant_by_standard_city_cell(&mut occ, cx, cz, LOCATION_OCCUPANT_TYPE);
        // The Release of the occupant found: the Rc dropped here.
        occ.is_none()
    }
    /// Returns false if the occupant does not expose the occupant interface; otherwise inserts it into the occupant list with a flag of 0.
    fn add_new_building_occupant(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        let Some(om) = self.occupant_manager.borrow().clone() else { return false };
        let occ = building_occupant.expect("occupant null (the original crashes)").as_occupant();
        om.insert_occupant(Some(&occ), 0)
    }
    /// Checks that the type is valid and the location is free, returning null otherwise.
    /// Creates a building occupant, takes a reference, sets its type and loads its building properties.
    /// Gets its bounding box, swapping x and z in both corners for rotations 1 and 3, then stores it back.
    /// The footprint rectangle, inset by half a cell on each side, is passed to the standard city cell area lookup; its result is unused.
    /// A negative y is replaced by the lot developer's lowest-or-highest area altitude over the footprint.
    /// Sets position and orientation, initialises the occupant and adds it as a building occupant, then releases its own reference. Returns the occupant if the add succeeded, otherwise null.
    fn add_new_building_occupant_at(
        &self,
        building_type: u32,
        out_pos: &mut [f32; 3],
        rotation: i32,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        if !self.is_building_type_valid(building_type) {
            return None;
        }
        if !BuildingDevelopmentSimulatorInterface::location_is_ok_for_new_building(
            self,
            building_type,
            out_pos[0],
            out_pos[2],
        ) {
            return None;
        }
        let bo = av_iface::services::ctx().building_occupant_statics().new_building_occupant();
        bo.set_building_type(building_type);
        self.load_building_properties(&*bo, building_type);
        let occ = bo.as_occupant();
        let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
        occ.get_bounding_box(&mut lo, &mut hi);
        if (rotation | 2) == 3 {
            lo.swap(0, 2);
            hi.swap(0, 2);
        }
        bo.set_bounding_box(&lo, &hi);
        let hw = (hi[0] - lo[0]) * 0.5f32;
        let hd = (hi[2] - lo[2]) * 0.5f32;
        let (x, z) = (out_pos[0], out_pos[2]);
        let r =
            GridRect { x1: (x - hw) + 0.5f32, y1: (z - hd) + 0.5f32, x2: -0.5f32 + (hw + x), y2: -0.5f32 + (hd + z) };
        let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        self.get_standard_city_cell_area(&r, &mut cells);
        if out_pos[1] < 0.0f32 {
            let area = GridRect { x1: lo[0], y1: lo[2], x2: hi[0], y2: hi[2] };
            let ld = self.lot_developer.borrow().clone().expect("+0xd8 lot developer null (the original crashes)");
            out_pos[1] = ld.get_lowest_or_highest_area_altitude_by_float_rect(&area, false, true);
        }
        occ.set_position(out_pos);
        bo.set_orientation(rotation);
        occ.init();
        let ok = BuildingDevelopmentSimulatorInterface::add_new_building_occupant(self, Some(&bo));
        if ok { Some(bo) } else { None }
    }
    /// Places the building at the centre of the given cell, at the terrain altitude, and returns the result of the position-based add.
    fn add_new_building_occupant_cell(
        &self,
        building_type: u32,
        cell_x: i32,
        cell_z: i32,
        rotation: i32,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        // l60 = {x, y, z}: CellCenterToPosition writes x and z (l52 = l60+8), the terrain gives y.
        let mut pos = [0f32; 3];
        let city = self.city.borrow().clone().expect("+0x30 city null (the original crashes)");
        let (mut x, mut z) = (0f32, 0f32);
        city.cell_center_to_position(cell_x, cell_z, &mut x, &mut z);
        pos[0] = x;
        pos[2] = z;
        let terrain = self.terrain.borrow().clone().expect("+0x68 terrain null (the original crashes)");
        pos[1] = terrain.get_altitude(pos[0], pos[2]);
        // The result of the position-based add is returned unchanged.
        self.add_new_building_occupant_at(building_type, &mut pos, rotation)
    }
    /// Returns the occupant's demolition cost from the `0x099afacd` property, or 0 when it has none.
    fn get_cost_of_occupant_demolition(
        &self,
        building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>,
        _flags: u32,
    ) -> i64 {
        let occ = building_occupant.expect("occupant null (the original crashes)").as_occupant();
        let h = occ.as_property_holder();
        prop_i64(h.as_deref(), PROP_DEMOLITION_COST).unwrap_or(0)
    }
    /// Clamps the requested count to the map size, then copies that many building type keys in bucket order.
    fn get_all_building_types(&self, out_values: Option<&mut [u32]>, out_count: &mut u32) {
        BUILDING_EXEMPLAR_KEY_MAP.with(|m| {
            let m = m.borrow();
            let n = m.len().trunc::<u32>();
            if *out_count > n {
                *out_count = n;
            }
            let Some(out) = out_values else { return };
            if *out_count == 0 {
                return;
            }
            let mut i = 0usize;
            for k in m.keys() {
                out[i] = *k;
                i += 1;
                if i.trunc::<u32>() >= *out_count {
                    return;
                }
            }
        });
    }
    /// Clears the vector, then fills it with all building type keys in bucket order.
    fn get_all_building_types_vec(&self, out_values: &mut Vec<u32>) {
        out_values.clear();
        BUILDING_EXEMPLAR_KEY_MAP.with(|m| out_values.extend(m.borrow().keys().copied()));
    }
    /// Clears the vector, then fills it with all family keys in bucket order.
    fn get_all_building_family_types(&self, out_values: &mut Vec<u32>) {
        out_values.clear();
        BUILDING_FAMILY_MAP.with(|m| out_values.extend(m.borrow().keys().copied()));
    }
    /// Fills in the persistent resource key for a building type.
    fn get_building_key_from_type(&self, building_type: u32, out_key: &mut PersistResourceKey) -> bool {
        match BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().get(&building_type).copied()) {
            Some(k) => {
                *out_key = k;
                true
            }
            None => false,
        }
    }
    /// Reports whether the building type is valid.
    fn is_building_type_valid(&self, building_type: u32) -> bool {
        BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().contains(&building_type))
    }
    /// True if the value is a family or a building type.
    fn is_building_family_type_valid(&self, family_type: u32) -> bool {
        BUILDING_FAMILY_MAP.with(|m| m.borrow().contains(&family_type))
            || BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().contains(&family_type))
    }
    /// Adds every building type the filter accepts (a null filter accepts all) to the set, in bucket order.
    /// Returns the number of types that passed, whether newly inserted or already present.
    fn get_building_types_by_filter(
        &self,
        out_types: &mut UnorderedSet<u32>,
        type_filter: Option<&Rc<dyn BuildingTypeFilter>>,
    ) -> u32 {
        let keys: Vec<u32> = BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().keys().copied().collect());
        let mut n = 0u32;
        for t in keys {
            if let Some(f) = type_filter
                && !f.filter_building_type(t)
            {
                continue;
            }
            out_types.insert(t);
            n = n.wrapping_add(1);
        }
        n
    }
    /// A family adds its member types and returns their count as a 64-bit value.
    /// A plain building type adds itself and returns 0; anything else returns 0.
    fn get_building_types_by_family(&self, out_types: &mut UnorderedSet<u32>, family_type: u32) -> u64 {
        let fam = BUILDING_FAMILY_MAP.with(|m| m.borrow().get(&family_type).cloned());
        let Some(types) = fam else {
            if BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().contains(&family_type)) {
                out_types.insert(family_type);
            }
            return 0;
        };
        let count = types.len() as u64;
        // `int v36 = bytes >> 2`: the loop runs only for a positive int count.
        let n = count.trunc::<i32>();
        for &t in types.iter().take(n.max(0).wrap::<usize>()) {
            out_types.insert(t);
        }
        count
    }
    /// A family assigns its member types to the vector and returns their count.
    /// A plain building type becomes the vector's only element and the function returns 0; anything else returns 0.
    fn get_building_types_by_family_vec(&self, out_types: &mut Vec<u32>, family_type: u32) -> i32 {
        if let Some(types) = BUILDING_FAMILY_MAP.with(|m| m.borrow().get(&family_type).cloned()) {
            // vector::assign (its self-assignment check cannot happen here: a0 is not the map's vector).
            out_types.clear();
            out_types.extend_from_slice(&types);
            return types.len().trunc::<i32>();
        }
        if !BUILDING_EXEMPLAR_KEY_MAP.with(|m| m.borrow().contains(&family_type)) {
            return 0;
        }
        out_types.clear();
        out_types.push(family_type);
        0
    }
    /// True if the building equals the family or is listed in it.
    fn is_building_in_family(&self, building: u32, family: u32) -> bool {
        if building == family {
            return true;
        }
        BUILDING_FAMILY_MAP.with(|m| m.borrow().get(&family).is_some_and(|v| v.contains(&building)))
    }
    /// Returns the foundation type keys and the number of them.
    fn get_all_foundation_types(&self, out_types: &mut Vec<u32>) -> i32 {
        out_types.clear();
        FOUNDATION_KEY_MAP.with(|m| {
            let m = m.borrow();
            out_types.extend(m.keys().copied());
            m.len().trunc::<i32>()
        })
    }
    /// Fills in the persistent resource key for a foundation type.
    fn get_foundation_key_from_type(&self, foundation_type: u32, out_key: &mut PersistResourceKey) -> bool {
        match FOUNDATION_KEY_MAP.with(|m| m.borrow().get(&foundation_type).copied()) {
            Some(k) => {
                *out_key = k;
                true
            }
            None => false,
        }
    }
    /// Returns false if the occupant does not expose the occupant interface; otherwise inserts it into the occupant list with a flag of 0.
    fn add_new_foundation_occupant(&self, foundation_occupant: Option<&Rc<dyn FoundationOccupantInterface>>) -> bool {
        let Some(om) = self.occupant_manager.borrow().clone() else { return false };
        let occ = foundation_occupant.expect("occupant null (the original crashes)").as_occupant();
        om.insert_occupant(occ.as_ref(), 0)
    }
    /// Creates a foundation occupant, takes a reference, sets its type and loads its properties. If loading fails, releases it and returns false.
    /// Otherwise builds the footprint rectangle in double precision, inset by half a cell on each side, and passes it to the standard city cell area lookup.
    /// A negative y is replaced by the lot developer's lowest-or-highest area altitude over those cells, and the new value is kept in the position.
    /// A base that is not a non-negative number (NaN included) is replaced by the lot developer's highest-or-lowest altitude over the cells.
    /// The height `y - base` is raised to at least 0.5; a NaN height is left as it is.
    /// Sets position, size, usage and orientation, initialises the occupant, adds it as a foundation occupant and releases its own reference. Returns that add's result.
    /// The y value lives in a local copy, which is what gets passed to position setting.
    fn add_new_foundation_occupant_at(
        &self,
        foundation_type: u32,
        usage: i32,
        center: &[f32; 3],
        width: f32,
        depth: f32,
        orientation: i32,
        base_altitude: f32,
    ) -> bool {
        let fo: Rc<dyn FoundationOccupantInterface> = ::av_lib::foundation_occupant::FoundationOccupant::new();
        fo.set_foundation_type(foundation_type);
        if !BuildingDevelopmentSimulatorInterface::load_foundation_properties(self, Some(&fo), foundation_type) {
            return false;
        }
        let mut pos = *center;
        let (x, z) = (f64::from(pos[0]), f64::from(pos[2]));
        let hw = f64::from(width) * 0.5f64;
        let hd = f64::from(depth) * 0.5f64;
        let r = GridRect {
            x1: ((x - hw).to_f32_lossy()) + 0.5f32,
            y1: ((z - hd).to_f32_lossy()) + 0.5f32,
            x2: ((hw + x).to_f32_lossy()) + -0.5f32,
            y2: ((hd + z).to_f32_lossy()) + -0.5f32,
        };
        let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        self.get_standard_city_cell_area(&r, &mut cells);
        let ld = || self.lot_developer.borrow().clone().expect("+0xd8 lot developer null (the original crashes)");
        if pos[1] < 0.0f32 {
            pos[1] = ld().get_lowest_or_highest_area_altitude_by_int_rect(&cells, false, true);
        }
        let base = if base_altitude >= 0.0f32 {
            base_altitude
        } else {
            ld().get_lowest_or_highest_area_altitude_by_int_rect(&cells, true, true)
        };
        let h = pos[1] - base;
        let height = if 0.5f32 <= h || h.is_nan() { h } else { 0.5f32 };
        let size = [width, height, depth];
        let occ = fo.as_occupant().expect("AsOccupant null (the original crashes)");
        occ.set_position(&pos);
        fo.set_size(&size);
        fo.set_usage(usage);
        fo.set_orientation(orientation);
        occ.init();

        BuildingDevelopmentSimulatorInterface::add_new_foundation_occupant(self, Some(&fo))
    }
    /// Removes the occupant from the occupant list with the removal flag set and returns the result.
    fn demolish_foundation_occupant(
        &self,
        foundation_occupant: Option<&Rc<dyn FoundationOccupantInterface>>,
        _flags: u32,
    ) -> i32 {
        let occ = foundation_occupant.expect("occupant null (the original crashes)").as_occupant();
        let om = self.occupant_manager.borrow().clone().expect("+0x38 null (the original crashes)");
        i32::from(om.remove_occupant(occ.as_ref(), true, 0))
    }
    /// Foundation occupants have no demolition cost; always returns 0.
    fn get_cost_of_occupant_demolition_foundation(
        &self,
        _foundation_occupant: Option<&Rc<dyn FoundationOccupantInterface>>,
        _flags: u32,
    ) -> i64 {
        0
    }
    /// Makes the foundation type's exemplar (the given type, or the occupant's own type if 0) the occupant's default exemplar, loaded through the resource manager.
    /// Sets the occupant's max height from the `0x88fcc3e3` property. Returns false if the type or its resource is missing.
    fn load_foundation_properties(
        &self,
        foundation_occupant: Option<&Rc<dyn FoundationOccupantInterface>>,
        foundation_type: u32,
    ) -> bool {
        let fo = foundation_occupant.expect("occupant null (the original crashes)");
        let occ = fo.as_occupant().expect("AsOccupant null (the original crashes)");
        let holder = occ.as_property_holder();
        let eph = holder.as_ref().and_then(|h| h.as_exemplar_property_holder());
        let ty = if foundation_type == 0 { fo.get_foundation_type().cast_unsigned() } else { foundation_type };
        let Some(key) = FOUNDATION_KEY_MAP.with(|m| m.borrow().get(&ty).copied()) else { return false };
        let rm = self.rm.borrow().clone().expect("+0x40 spRM null (the original crashes)");
        let Some(ex) = rm_get_exemplar(&*rm, &key) else { return false };
        eph.as_ref().expect("cISCExemplarPropertyHolder null (the original crashes)").set_default_exemplar(Some(&ex));
        let mut h = 0f32;
        if holder.as_deref().is_some_and(|hd| prop_f32(hd, PROP_FOUNDATION_HEIGHT, &mut h)) {
            fo.set_max_height(h);
        }
        // Releases: the exemplar, then the cISCExemplarPropertyHolder (drop order).
        true
    }
    /// Returns the lot retaining wall type keys and the number of them.
    fn get_all_lot_retaining_wall_types(&self, out_types: &mut Vec<u32>) -> i32 {
        out_types.clear();
        LOT_RETAINING_WALL_KEY_MAP.with(|m| {
            let m = m.borrow();
            out_types.extend(m.keys().copied());
            m.len().trunc::<i32>()
        })
    }
    /// Fills in the persistent resource key for a lot retaining wall type.
    fn get_lot_retaining_wall_key_from_type(&self, wall_type: u32, out_key: &mut PersistResourceKey) -> bool {
        match LOT_RETAINING_WALL_KEY_MAP.with(|m| m.borrow().get(&wall_type).copied()) {
            Some(k) => {
                *out_key = k;
                true
            }
            None => false,
        }
    }
    /// Makes the wall type's exemplar (the given type, or the occupant's own wall type if 0) the occupant's default exemplar, loaded through the resource manager.
    /// Returns false if the type or its resource is missing.
    fn load_lot_retaining_wall_properties(
        &self,
        wall_occupant: Option<&Rc<dyn LotRetainingWallOccupantInterface>>,
        wall_type: u32,
    ) -> bool {
        let w = wall_occupant.expect("occupant null (the original crashes)");
        let occ = w.as_occupant().expect("AsOccupant null (the original crashes)");
        // AsPropertyHolder (slot 6): called, result unused.
        let eph = occ.as_property_holder().and_then(|h| h.as_exemplar_property_holder());
        let ty = if wall_type == 0 { w.get_retaining_wall_type().cast_unsigned() } else { wall_type };
        let Some(key) = LOT_RETAINING_WALL_KEY_MAP.with(|m| m.borrow().get(&ty).copied()) else { return false };
        let rm = self.rm.borrow().clone().expect("+0x40 spRM null (the original crashes)");
        let Some(ex) = rm_get_exemplar(&*rm, &key) else { return false };
        eph.as_ref().expect("cISCExemplarPropertyHolder null (the original crashes)").set_default_exemplar(Some(&ex));
        true
    }
    /// Returns the developer type for the given purpose and wealth.
    fn get_developer_type(
        &self,
        purpose: BuildingOccupant_PurposeType,
        wealth: BuildingOccupant_WealthType,
    ) -> BuildingDevelopmentSimulator_DeveloperType {
        Self::get_developer_type_static(purpose, wealth)
    }
    /// Returns the wealth level for a developer type.
    fn get_wealth(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType) -> BuildingOccupant_WealthType {
        Self::get_wealth_static(developer_type)
    }
    /// Resolves the developer type for the purpose and wealth, then returns that developer.
    fn get_developer(
        &self,
        purpose_type: BuildingOccupant_PurposeType,
        wealth_type: BuildingOccupant_WealthType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        let t = self.get_developer_type(purpose_type, wealth_type);
        self.get_developer_by_type(t)
    }
    /// Returns the developer of the given type, or None if there is none.
    fn get_developer_by_type(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        self.developers.borrow().get(&developer_type.0).cloned().flatten()
    }
    /// Returns a copy of the developer map; developers with no Rc are left out.
    fn get_developers(&self) -> BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>> {
        self.developers.borrow().iter().filter_map(|(k, v)| v.clone().map(|d| (*k, d))).collect()
    }
    /// Returns the tract developer.
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        self.tract_developer.borrow().clone()
    }
    /// Returns the lot developer.
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        self.lot_developer.borrow().clone()
    }
    /// Returns the exemplar name for a type; inserts an empty string if it is absent.
    fn get_exemplar_name(&self, type_id: u32) -> EngineString {
        EXEMPLAR_NAME_MAP
            .with(|m| EngineString::from_str(m.borrow_mut().get_or_insert_with(type_id, EngineString::new).as_str()))
    }
    /// Returns the building name for a type; inserts an empty string if it is absent.
    fn get_building_name(&self, type_id: u32) -> EngineString {
        BUILDING_NAME_MAP
            .with(|m| EngineString::from_str(m.borrow_mut().get_or_insert_with(type_id, EngineString::new).as_str()))
    }
    /// Returns the building profile for a type, inserting a zeroed profile if it is absent.
    fn get_building_profile(&self, type_id: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        BUILDING_PROFILE_MAP.with(|m| {
            m.borrow_mut().get_or_insert_with(type_id, || Rc::new(BuildingOccupant_BuildingProfile::default())).clone()
        })
    }
    /// Returns the building profile for a type, or None if it is absent.
    fn get_building_profile_ptr(&self, type_id: u32) -> Option<Rc<BuildingOccupant_BuildingProfile>> {
        BUILDING_PROFILE_MAP.with(|m| m.borrow().get(&type_id).cloned())
    }
    /// Returns the `0x49cac341` property and the sum of budget item costs from the type's building profile, taken from [`BUILDING_PROFILE_EXT`]; None when the type has no profile.
    fn get_building_profile_costs(&self, type_id: u32) -> Option<(i64, i64)> {
        if !BUILDING_PROFILE_MAP.with(|m| m.borrow().get(&type_id).is_some()) {
            return None;
        }
        let ext = Self::building_profile_ext(type_id).unwrap_or_default();
        Some((ext.value_40, ext.budget_item_cost_sum))
    }
    /// Returns the building map grid, if set.
    fn get_building_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.building_map.borrow().clone()
    }
    /// Returns the building map key for a type as an 8-bit value: wealth + purpose * 4 + 1, using the type's profile (a default profile is inserted if absent).
    fn get_building_map_key(&self, type_id: u32) -> i32 {
        let p = BUILDING_PROFILE_MAP.with(|m| {
            m.borrow_mut().get_or_insert_with(type_id, || Rc::new(BuildingOccupant_BuildingProfile::default())).clone()
        });
        i32::from(p.wealth.wrapping_add(p.purpose.wrapping_mul(4)).wrapping_add(1).trunc::<u8>())
    }
    /// Builds the lookup key for a purpose and wealth pair as `(wealth + purpose * 4 + 1)`, truncated to a byte.
    fn get_building_map_key_by_type(
        &self,
        purpose_type: BuildingOccupant_PurposeType,
        wealth_type: BuildingOccupant_WealthType,
    ) -> i32 {
        i32::from(wealth_type.0.wrapping_add(purpose_type.0.wrapping_mul(4)).wrapping_add(1).trunc::<u8>())
    }
    /// Returns a copy of the special-building list. Null entries are left out.
    fn get_special_buildings(&self) -> Vec<Rc<dyn OccupantInterface>> {
        self.special_buildings.borrow().iter().flatten().cloned().collect()
    }
    /// Returns the maximum capacity for a zone, purpose and wealth combination, looked up via the building map key.
    /// The stored value is truncated to an integer and converted back to float. Returns `0.0` when no entry exists.
    fn get_max_capacity(
        &self,
        zone_type: ZoneManager_ZoneType,
        purpose_type: BuildingOccupant_PurposeType,
        wealth_type: BuildingOccupant_WealthType,
    ) -> f32 {
        // Virtual slot 43 on this; the key is (int zone, the byte it returns).
        let k = self.get_building_map_key_by_type(purpose_type, wealth_type).trunc::<u8>();
        ZONE_CAPACITY_MAP.with(|m| match m.borrow().get(&(zone_type.0.cast_signed(), k)) {
            Some(v) => cvttss2si(*v).to_f32_lossy(),
            None => 0.0,
        })
    }
    /// Checks whether a construction profile can be built at its cell, returning the first failure reason found:
    /// - the zone must accept the building (`BuildingFitsInZone`) for the profile's zone type, else reason 0;
    /// - a lot must exist at the cell, else reason 3;
    /// - unless the power cheat is enabled, the low byte of the supply value must pass, else reason 5;
    /// - if both land value bounds are 0, the land value type must match the profile's type, else reason 2 (purposes 7..9 skip this);
    /// - otherwise the land value must lie within the profile's bounds, else reason 1;
    /// - the lot's state must be 1, else reason 4.
    fn is_suitable_for_construction(
        &self,
        construction_profile: &BuildingDevelopmentSimulator_ConstructionProfile,
        out_reason_for_failure: &mut BuildingDevelopmentSimulator_ReasonForFailure,
    ) -> bool {
        let (x, z) = (construction_profile.cell_x, construction_profile.cell_z);
        let zm = self.zone_manager.borrow().clone().expect("+0x48 null (the original crashes)");
        // movsbl %al, %esi: only the low byte of the zone type, sign-extended.
        let zone = i32::from(zm.get_zone_type(x, z).trunc::<i8>()).cast_unsigned();
        let reason = 'r: {
            if !self.building_fits_in_zone(construction_profile.zone_category, zone) {
                break 'r 0;
            }
            let lm = self.lot_manager.borrow().clone().expect("+0x50 null (the original crashes)");
            let Some(lot) = lm.get_lot(x, z, true) else { break 'r 3 };
            if self.cheat_ignore_power_flag() == 0 {
                let pw = self.power_sim.borrow().clone().expect("+0x60 null (the original crashes)");
                // testb %al, %al.
                if pw.get_supply_value(x, z).trunc::<u8>() == 0 {
                    break 'r 5;
                }
            }
            let lv = self.land_value_sim.borrow().clone().expect("+0x58 null (the original crashes)");
            if construction_profile.density_min == 0 && construction_profile.density_max == 0 {
                let t = lv.get_land_value_type(x, z);
                if construction_profile.zone_category.wrapping_sub(7) >= 3
                    && t.cast_unsigned() != construction_profile.wealth
                {
                    break 'r 2;
                }
            } else {
                let v = lv.get_land_value(x, z);
                if v < construction_profile.density_min || v > construction_profile.density_max {
                    break 'r 1;
                }
            }
            if lot.get_state().0 == 1 {
                return true;
            }
            4
        };
        *out_reason_for_failure = BuildingDevelopmentSimulator_ReasonForFailure(reason);
        false
    }
    /// Places the building by passing the profile's type, cell x and z, and rotation to the placement routine.
    fn plop_building(
        &self,
        construction_profile: &BuildingDevelopmentSimulator_ConstructionProfile,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.add_new_building_occupant_cell(
            construction_profile.building_type,
            construction_profile.cell_x,
            construction_profile.cell_z,
            construction_profile.rotation,
        )
    }
    /// Returns the free construction resources: supply minus demand, as an unsigned 16-bit value, or 0 when negative.
    fn get_free_construction_resources(&self) -> i32 {
        let d = self.demand.borrow().clone().expect("+0xe0 null (the original crashes)");
        let supply = d.query_supply_value();
        let demand = d.query_demand_value();
        let diff = cvttss2si(supply - demand);
        if diff >= 0 { i32::from(diff.trunc::<u16>()) } else { 0 }
    }
    /// Returns the total construction resource supply, truncated to an unsigned 16-bit value.
    fn get_total_construction_resources(&self) -> i32 {
        let d = self.demand.borrow().clone().expect("+0xe0 null (the original crashes)");
        i32::from(cvttss2si(d.query_supply_value()).trunc::<u16>())
    }
    /// Tries to claim `a0` construction resources. If demand plus `a0` still fits within supply, adds `a0` to demand, runs the follow-up update, and returns `true`.
    fn claim_construction_resources(&self, amount: u16) -> bool {
        let d = self.demand.borrow().clone().expect("+0xe0 null (the original crashes)");
        let amount_f = i32::from(amount).to_f32_lossy();
        let new_demand = d.query_demand_value() + amount_f;
        let supply = d.query_supply_value();
        if !(supply >= new_demand) {
            return false;
        }
        d.add_to_demand_value(amount_f);
        d.end_of_cycle();
        true
    }
    /// Releases `a0` construction resources by subtracting them from demand, then runs the same follow-up update.
    fn release_construction_resources(&self, amount: u16) {
        let d = self.demand.borrow().clone().expect("+0xe0 null (the original crashes)");
        d.add_to_demand_value((-i32::from(amount)).to_f32_lossy());
        d.end_of_cycle();
    }
    /// Returns the day of the last successful build for a developer type, or 0 if none is recorded.
    fn get_day_of_last_successful_build(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        self.last_build_day_ref().get(&developer_type).map_or(0, |d| (*d).cast_signed())
    }
    /// Returns the stage population multiplier for the city's current difficulty level.
    fn get_stage_population_multiplier(&self) -> f32 {
        let city = self.city.borrow().clone().expect("+0x30 city null (the original crashes)");
        let i = i64::from(city.get_difficulty_level());
        // movss (begin + i * 4): no bounds check in the original; out of range panics here.
        self.stage_multipliers_ref()[i.wrap::<usize>()]
    }
    /// Returns whether the ignore-plumbing cheat is enabled.
    fn cheat_ignore_plumbing(&self) -> bool {
        self.cheat_ignore_plumbing_flag() != 0
    }
    /// Returns whether the ignore-power cheat is enabled.
    fn cheat_ignore_power(&self) -> bool {
        self.cheat_ignore_power_flag() != 0
    }
    /// Returns whether the ignore-caps cheat is enabled.
    fn cheat_ignore_caps(&self) -> bool {
        self.cheat_ignore_caps_flag() != 0
    }
    /// Returns whether the debug-growth cheat is enabled.
    fn cheat_debug_growth(&self) -> bool {
        self.cheat_debug_growth_flag() != 0
    }
    /// Returns whether the coffee-bar cheat is enabled.
    fn cheat_coffee_bar(&self) -> bool {
        self.cheat_coffee_bar_flag() != 0
    }
}

/// Command ID for the `PlaceBuilding` command.
pub const CMD_PLACE_BUILDING: u32 = 0x0b99_ae81;
/// Name the `PlaceBuilding` command is registered under.
pub const CMD_PLACE_BUILDING_NAME: &str = "PlaceBuilding";

/// Registers the `PlaceBuilding` command with the command server at initialisation.
/// The command server must exist first, since registering against a null server crashes.
fn register_place_building_command() {
    ctx().command_server().register_command(CMD_PLACE_BUILDING, CMD_PLACE_BUILDING_NAME, None);
}

/// Unregisters the `PlaceBuilding` command from the command server on shutdown.
fn unregister_place_building_command() {
    ctx().command_server().unregister_command(CMD_PLACE_BUILDING);
}

#[cfg(test)]
mod tests_place_building_command;

#[cfg(test)]
mod tests_reward_costs;

#[cfg(test)]
mod tests_suitable_for_construction;

/// Exemplar property ID holding the exemplar type. Read during both static and dynamic exemplar initialisation.
const PROP_EXEMPLAR_TYPE_R_O0_12: u32 = 0x10;
/// Resource type ID of the exemplar entries listed during static initialisation.
const EXEMPLAR_RESOURCE_TYPE_R_O0_12: u32 = 0x6534_284a;

#[cfg(test)]
mod tests_zone_tables;

#[cfg(test)]
mod tests_growth;

#[cfg(test)]
mod tests_read_counts;

#[cfg(test)]
mod tests_plain_state;
