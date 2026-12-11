use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::sync::{Mutex, MutexGuard};

use ::av_lib::load_save_help::{LoadError, read_i32_checked, read_u32_checked};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::class_registry::GuidClock;
use framework::random::Random;

/// Salt of `sRandom`'s seed (`xorl $0xac09_c0e8` in the initializer; alone when the date's julian
/// day is 0).
pub const RANDOM_SEED_XOR: u32 = 0xac09_c0e8;

/// `sRandom` is an `Random` seeded from the local wall-clock time, as seconds since Julian day 0 (a program-start generator), xor'd with [`RANDOM_SEED_XOR`].
/// [`global_init`] seeds it. If it was never called, the first use seeds it from the clock. Either way the seed comes from the clock.
static RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

/// Seeds the global random source from the local time read through `clock`.
/// Percentage and zero/one constants are defined once, where their types live.
pub fn global_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(Random::new(seed).game_static());
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay delivers posted zone-change messages
    /// ([`with_giant_replay_defer_growth_capacity`]).
    static PORT_GIANT_REPLAY_DEFER_GROWTH_CAPACITY: Cell<bool> = const { Cell::new(false) };
    /// Growth developers that recorded a deferred `update_max_capacity` rectangle during the active giant replay.
    static PORT_GIANT_REPLAY_DEFERRED_GROWTH: RefCell<Vec<Weak<GrowthDeveloper>>> = const { RefCell::new(Vec::new()) };
}

/// This exists only in Avenue: runs `f` with `GrowthDeveloper::update_max_capacity` calls coalesced into a single
/// bounding rectangle per developer, flushed once via [`flush_deferred_max_capacities`]. Ignored in deterministic runs.
pub fn with_giant_replay_defer_growth_capacity<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_DEFER_GROWTH_CAPACITY.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_DEFER_GROWTH_CAPACITY.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether `GrowthDeveloper::update_max_capacity` is coalescing calls during a live giant
/// city replay.
pub fn giant_replay_defer_growth_capacity() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_DEFER_GROWTH_CAPACITY.with(Cell::get)
}

/// This exists only in Avenue: flushes all `GrowthDeveloper::update_max_capacity` rectangles coalesced during a live
/// giant city replay. Returns how many developers were flushed.
pub fn flush_deferred_max_capacities() -> usize {
    let list = PORT_GIANT_REPLAY_DEFERRED_GROWTH.with(|v| std::mem::take(&mut *v.borrow_mut()));
    let mut flushed = 0usize;
    for weak in list {
        if let Some(gd) = weak.upgrade()
            && let Some(rect) = gd.deferred_capacity_rect.take()
        {
            gd.update_max_capacity(&rect);
            flushed += 1;
        }
    }
    flushed
}

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Class identifier of the growth developer in the serialization registry.
pub const CLSID_GROWTH_DEVELOPER: u32 = 0x0990_c138;
/// Interface ID passed when reading each simulation grid. The same ID is used for the u8, short and unsigned short grids.
pub const IID_SIM_GRID: u32 = 0xc9bd_939a;
/// Interface ID answered by query with the message-target-2 interface.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Message type for the notification added on init and removed on shutdown.
pub const MSG_GROWTH_DEVELOPER_A: u32 = <msg::LotStateChanged as MessageId>::ID;
pub const MSG_GROWTH_DEVELOPER_B: u32 = <msg::ZoneChange as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::LotStateChanged, msg::ZoneChange];

/// `d_100a19110`: `ConvertZoneToType`'s table for zones 1..=9 (read from the binary).
pub const ZONE_TO_TYPE: [i32; 9] = [1, 1, 1, 2, 2, 2, 3, 3, 3];
/// Construction info for developer type 3 and purposes 5..=8.
pub const CONSTRUCTION_ZONE_BY_PURPOSE: [u32; 4] = [7, 8, 8, 8];

use framework::x86::cvttss2si as cvtt_i32;

/// Evaluates the response curve at `x` from its stored points.
/// The av_iface curve has no output method yet, so this performs the same evaluation the demand and land value simulators use.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// Adds the curve output at each tract's trip length to the tract's desirability: `cell = (int)(output + cell)`.
/// The curve is built once and every tract is independent, so large grids run on the thread pool with the result of
/// the sequential walk for any thread count.
fn add_curve_to_tracts(c: &ResponseCurve, mins: &[i32], cells: &mut [i16]) {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut curve = ::av_lib::response_curve::ResponseCurve::new();
    curve.set_data(&pts);
    ::av_lib::map_utilities::map_cells(cells, |n, cell| {
        let out = curve.get_output_value(mins[n].to_f32_lossy());
        *cell = cvtt_i32(out + f32::from(*cell)).trunc::<i16>();
    });
}

/// The 32-byte scan iterator object. Init sets its first three words to 0, the fourth to 1,
/// the next two to `INT_MIN` and the last two to `INT_MAX`. `SetTractSize` rewrites the last four
/// words as the tract rectangle (0, 0, countX - 1, countZ - 1) of the `working_desirability_map`
/// grid. Read by `DoIdle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrowthScanIterator {
    pub state: i32,
    pub cur_x: i32,
    pub cur_z: i32,
    pub step: i32,
    /// The x1, z1, x2 and z2 corners of the rectangle, in that order.
    pub rect: GridRect<i32>,
}

impl Default for GrowthScanIterator {
    /// Initial values for a new growth developer.
    fn default() -> Self {
        Self {
            state: 0,
            cur_x: 0,
            cur_z: 0,
            step: 1,
            rect: GridRect { x1: i32::MIN, y1: i32::MIN, x2: i32::MAX, y2: i32::MAX },
        }
    }
}

type Curve = RefCell<Option<Box<ResponseCurve>>>;

/// Plain-data core of [`GrowthDeveloper`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct GrowthDeveloperState {
    /// Set by Init, cleared by Shutdown.
    pub initialized: bool,
    pub purpose: i32,
    pub wealth: i32,
    pub construction_f4_70: i32,
    /// Size of a tract (64 in the constructor).
    pub tract_size: u8,
    /// The density bounds copied by `GetConstructionInfo`.
    pub density_min: u8,
    pub density_max: u8,
    pub desirability_threshold: i32,
    /// 80.
    pub decline_threshold: i32,
    /// 1.
    pub demand_from_population_enabled: u8,
    /// A list of response curves.
    pub stage_curves: Vec<ResponseCurve>,
    /// The power, water, fire coverage and park caps (0, 3, 3, 6).
    pub power_supply_cap: u8,
    pub water_supply_cap: u8,
    pub fire_coverage_cap: u8,
    pub park_cap: u8,
    /// Abandonment threshold for each density type.
    pub abandonment_thresholds: BTreeMap<u32, f32>,
    /// 1.
    pub monopoly_use: i32,
    /// A map from `u32` keys to `Percentage` values.
    pub style_percentages: BTreeMap<u32, Percentage>,
    pub sub_type: i32,
    pub type_: i32,
    /// Map update state (0 = finished, 1 = requested, less than 17 lists valid).
    pub map_update_state: i32,
    pub update_start_date: i32,
    pub scan_iterator: Option<Box<GrowthScanIterator>>,
    pub special_building_cursor: u64,
    /// Growth and decline lists.
    pub growth_list: Vec<GrowthDeveloper_GrowthItem>,
    pub decline_list: Vec<GrowthDeveloper_GrowthItem>,
    /// Serialized as a 32-bit signed int.
    pub last_population_demand: i32,
    /// Unlike the original game, the constructor never writes this field (the zeroing stops before
    /// it); here it starts at 0.
    pub total_capacity: i32,
    /// A list of ints holding the subjective thresholds (low, high).
    pub subjective_low: Vec<i32>,
    pub subjective_high: Vec<i32>,
}

impl GrowthDeveloperState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            purpose: 0,
            wealth: 0,
            construction_f4_70: 0,
            tract_size: 64,
            density_min: 0,
            density_max: 0,
            desirability_threshold: 80,
            decline_threshold: 80,
            demand_from_population_enabled: 1,
            stage_curves: Vec::new(),
            power_supply_cap: 0,
            water_supply_cap: 3,
            fire_coverage_cap: 3,
            park_cap: 6,
            abandonment_thresholds: BTreeMap::new(),
            monopoly_use: 1,
            style_percentages: BTreeMap::new(),
            sub_type: 0,
            type_: 0,
            map_update_state: 0,
            update_start_date: 0,
            scan_iterator: None,
            special_building_cursor: 0,
            growth_list: Vec::new(),
            decline_list: Vec::new(),
            last_population_demand: 0,
            total_capacity: 0,
            subjective_low: Vec::new(),
            subjective_high: Vec::new(),
        }
    }
}

/// The developer implements the growth developer, message target and serializable interfaces.
/// The pointer members are `Option<Rc<..>>` (the Rc does the reference counting) and
/// the heap curves are `Option<Box<ResponseCurve>>`.
pub struct GrowthDeveloper {
    /// Self handle: `target`, `set_occupancy` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    pub ref_count: framework::refcount::RefCount,
    /// The city, set in Init.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server, set in Init. Init registers the message ids 0xe8bda2e7 and 0x07699455
    /// on the message target interface.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The building development simulator.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// The land value simulator.
    pub land_value_sim: RefCell<Option<Rc<dyn LandValueSimulatorInterface>>>,
    /// The occupant manager, taken from the city's `GetOccupantManager()`.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The traffic simulator.
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    /// The zone manager.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// Init's property holder.
    pub property_holder: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
    /// The source demand.
    pub source_demand: RefCell<Option<Rc<dyn DemandInterface>>>,
    /// `EstimateDesirability` uses one land value simulator query when set and a different one when
    /// not.
    pub use_intrinsic_land_value: Cell<u8>,
    /// Curve over the land value map.
    pub land_value_curve: Curve,
    /// Curve over the land value simulator's slope map (float).
    pub slope_curve: Curve,
    /// A list of response curves, resized to 4 empty entries: one curve per pollution type.
    pub pollution_curves: RefCell<Vec<Option<Box<ResponseCurve>>>>,
    /// Curve over the aura simulator's value.
    pub park_curve: Curve,
    /// Curves over `GetProximityMap(1, 2, 3)` of the residential simulator.
    pub residential_proximity_curve_1: Curve,
    pub residential_proximity_curve_2: Curve,
    pub residential_proximity_curve_3: Curve,
    /// Curves over `GetProximityMap(0x3320, 0x3330)` of the commercial simulator.
    pub commercial_proximity_curve_a: Curve,
    pub commercial_proximity_curve_b: Curve,
    /// Curves over two of the residential simulator's float maps.
    pub school_grade_curve: Curve,
    pub hospital_grade_curve: Curve,
    /// Curve over the crime grid.
    pub crime_curve: Curve,
    /// Used by `DoIdle` only.
    pub trip_length_curve: Curve,
    /// Curve over the traffic simulator's value.
    pub commercial_traffic_curve: Curve,
    /// Curve over the aura simulator's value.
    pub landmark_curve: Curve,
    /// Curve over the aura simulator's value.
    pub transient_aura_curve: Curve,
    /// Int; 80 in the constructor's 8-byte store with the next field.
    pub base_desirability: Cell<i32>,
    /// A list of shared references to `OccupantInterface`.
    pub special_buildings: RefCell<VecDeque<Rc<dyn OccupantInterface>>>,
    /// A grid of unsigned bytes.
    pub zoned_cell_count_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A grid of 16-bit signed values.
    pub working_desirability_map: RefCell<Option<Rc<dyn SimGridInterface<i16>>>>,
    /// A grid of 16-bit signed values.
    pub desirability_map: RefCell<Option<Rc<dyn SimGridInterface<i16>>>>,
    /// A grid of 16-bit signed values.
    pub population_map: RefCell<Option<Rc<dyn SimGridInterface<i16>>>>,
    /// A grid of 16-bit unsigned values.
    pub capacity_map: RefCell<Option<Rc<dyn SimGridInterface<u16>>>>,
    /// A grid of 16-bit unsigned values.
    pub max_capacity_map: RefCell<Option<Rc<dyn SimGridInterface<u16>>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<GrowthDeveloperState>,
    /// This exists only in Avenue: union rectangle of `update_max_capacity` calls deferred during a live giant city
    /// replay ([`with_giant_replay_defer_growth_capacity`]).
    deferred_capacity_rect: Cell<Option<GridRect<i32>>>,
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

impl GrowthDeveloper {
    /// The current tract size.
    pub fn tract_size(&self) -> u8 {
        self.st.borrow().tract_size
    }
    state_accessors! {
        initialized, set_initialized: bool;
        purpose, set_purpose: i32;
        wealth, set_wealth: i32;
        construction_f4_70, set_construction_f4_70: i32;
        density_min, set_density_min: u8;
        density_max, set_density_max: u8;
        desirability_threshold, set_desirability_threshold: i32;
        decline_threshold, set_decline_threshold: i32;
        demand_from_population_enabled, set_demand_from_population_enabled: u8;
        power_supply_cap, set_power_supply_cap: u8;
        water_supply_cap, set_water_supply_cap: u8;
        fire_coverage_cap, set_fire_coverage_cap: u8;
        park_cap, set_park_cap: u8;
        monopoly_use, set_monopoly_use: i32;
        sub_type, set_sub_type: i32;
        type_, set_type_: i32;
        map_update_state, set_map_update_state: i32;
        update_start_date, set_update_start_date: i32;
        special_building_cursor, set_special_building_cursor: u64;
        last_population_demand, set_last_population_demand: i32;
        total_capacity, set_total_capacity: i32;
    }
    state_ref_accessors! {
        stage_curves, stage_curves_ref, stage_curves_mut: Vec<ResponseCurve>;
        abandonment_thresholds, abandonment_thresholds_ref, abandonment_thresholds_mut: BTreeMap<u32, f32>;
        style_percentages, style_percentages_ref, style_percentages_mut: BTreeMap<u32, Percentage>;
        scan_iterator, scan_iterator_ref, scan_iterator_mut: Option<Box<GrowthScanIterator>>;
        growth_list, growth_list_ref, growth_list_mut: Vec<GrowthDeveloper_GrowthItem>;
        decline_list, decline_list_ref, decline_list_mut: Vec<GrowthDeveloper_GrowthItem>;
        subjective_low, subjective_low_ref, subjective_low_mut: Vec<i32>;
        subjective_high, subjective_high_ref, subjective_high_mut: Vec<i32>;
    }
}

framework::concrete_slot!(GrowthDeveloper);

impl GrowthDeveloper {
    /// Starts with everything zero except: tract size 64; three fields at 80 and one at 1; caps (0, 3, 3, 6); monopoly use 1; and the pollution curve list holding four empty entries.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                ref_count: framework::refcount::RefCount::new(0),
                city: RefCell::new(None),
                ms2: RefCell::new(None),
                building_development_sim: RefCell::new(None),
                land_value_sim: RefCell::new(None),
                occupant_manager: RefCell::new(None),
                traffic_sim: RefCell::new(None),
                zone_manager: RefCell::new(None),
                property_holder: RefCell::new(None),
                source_demand: RefCell::new(None),
                use_intrinsic_land_value: Cell::new(0),
                land_value_curve: RefCell::new(None),
                slope_curve: RefCell::new(None),
                pollution_curves: RefCell::new(vec![None, None, None, None]),
                park_curve: RefCell::new(None),
                residential_proximity_curve_1: RefCell::new(None),
                residential_proximity_curve_2: RefCell::new(None),
                residential_proximity_curve_3: RefCell::new(None),
                commercial_proximity_curve_a: RefCell::new(None),
                commercial_proximity_curve_b: RefCell::new(None),
                school_grade_curve: RefCell::new(None),
                hospital_grade_curve: RefCell::new(None),
                crime_curve: RefCell::new(None),
                trip_length_curve: RefCell::new(None),
                commercial_traffic_curve: RefCell::new(None),
                landmark_curve: RefCell::new(None),
                transient_aura_curve: RefCell::new(None),
                base_desirability: Cell::new(80),
                special_buildings: RefCell::new(VecDeque::new()),
                zoned_cell_count_map: RefCell::new(None),
                working_desirability_map: RefCell::new(None),
                desirability_map: RefCell::new(None),
                population_map: RefCell::new(None),
                capacity_map: RefCell::new(None),
                max_capacity_map: RefCell::new(None),
                st: RefCell::new(GrowthDeveloperState::new()),
                deferred_capacity_rect: Cell::new(None),
            });
            GrowthDeveloper::publish_concrete(&rc);
            rc
        }
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4GrowthDeveloper without an Rc") as TargetRef
    }

    /// Sets the tract size. Setting the current size again does nothing.
    /// Otherwise stores it, applies it to the six grids, and resets the stored rectangle to the second grid's full extent: (0, 0, countX - 1, countZ - 1), with a count <= 0 giving 0.
    pub fn set_tract_size(&self, size: u8) {
        if self.tract_size() == size {
            return;
        }
        self.st.borrow_mut().tract_size = size;
        let f1e8 = self.zoned_cell_count_map.borrow().clone().expect("+0x1e8 null (the original does not test)");
        f1e8.set_tract_size(i32::from(size));
        let f1f0 = self.working_desirability_map.borrow().clone().expect("+0x1f0 null (the original does not test)");
        let ts = i32::from(self.tract_size());
        f1f0.set_tract_size(ts);
        self.desirability_map.borrow().clone().expect("desirabilityMap null").set_tract_size(ts);
        self.population_map.borrow().clone().expect("populationMap null").set_tract_size(ts);
        self.capacity_map.borrow().clone().expect("capacityMap null").set_tract_size(ts);
        self.max_capacity_map.borrow().clone().expect("maxCapacityMap null").set_tract_size(ts);
        let cx = f1f0.get_tract_count_x();
        let cz = f1f0.get_tract_count_z();
        let mut it = self.scan_iterator_mut();
        let it = it.as_mut().expect("+0x180 null (the original does not test)");
        it.rect.x1 = 0;
        it.rect.y1 = 0;
        it.rect.x2 = cx.wrapping_sub(1);
        it.rect.y2 = cz.wrapping_sub(1);
        if cx <= 0 {
            it.rect.x2 = 0;
        }
        if cz <= 0 {
            it.rect.y2 = 0;
        }
    }

    /// Adds `delta` to one cell of the capacity data, computed in 32 bits.
    /// If the result is negative, the lot's configuration and ID are queried (results discarded) and the cell is set to 0. Otherwise only the low 16 bits are stored.
    fn add_capacity_cell(lot: &dyn LotInterface, capacity: &[Vec<Cell<u16>>], tx: i32, tz: i32, delta: i32) {
        let v = i32::from(capacity[tx.wrap::<usize>()][tz.wrap::<usize>()].get()).wrapping_add(delta);
        if v >= 0 {
            capacity[tx.wrap::<usize>()][tz.wrap::<usize>()].set(v.trunc::<u16>());
            return;
        }
        if let Some(cfg) = lot.get_lot_configuration() {
            let _ = cfg.get_id();
        }
        capacity[tx.wrap::<usize>()][tz.wrap::<usize>()].set(0);
    }

    /// Adds or removes a lot's population capacity for a building. Returns nothing.
    /// The building's profile must have the given purpose. Capacity is the lot's capacity for its subtype, truncated to 16 bits and negated when removing.
    /// It is spread over the lot's `sx * sz` cells. Each cell in the capacity map's rectangle (far corner clamped to at least the near corner; z outer, x inner) gets the quotient, and the remainder goes to the tract at the lot's location. The running total capacity grows by this capacity.
    pub fn update_population_count(&self, lot: &dyn LotInterface, building: u32, add: bool) {
        let bds = ctx().building_development_sim();
        let profile = bds.get_building_profile(building);
        if self.purpose() != profile.purpose.cast_signed() {
            return;
        }
        let cap = i32::from(
            lot.get_capacity_by_developer_type(
                BuildingDevelopmentSimulator_DeveloperType(self.sub_type().cast_unsigned()),
                true,
            )
            .trunc::<u16>(),
        );
        let total = if add { cap } else { cap.wrapping_neg() };
        let (mut sx, mut sz) = (0u8, 0u8);
        lot.get_size(&mut sx, &mut sz);
        let area = i32::from(sx) * i32::from(sz);
        // A lot without cells has nothing to spread the capacity over.
        if area == 0 {
            return;
        }
        let per_cell = total / area;
        let remainder = total.wrapping_sub(per_cell.wrapping_mul(area));
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let (x1, z1) = (rect.x1, rect.y1);
        let xmax = if rect.x2 < x1 { x1 } else { rect.x2 };
        let zmax = if rect.y2 < z1 { z1 } else { rect.y2 };
        let cap_map = self.capacity_map.borrow().clone().expect("capacityMap null (the original does not test)");
        let data_ptr = cap_map.get_grid_data();
        let shift = cap_map.get_tract_shift();
        let data = &data_ptr;
        let mut z = z1;
        loop {
            let mut x = x1;
            loop {
                Self::add_capacity_cell(
                    lot,
                    data,
                    x.wrapping_shr(shift.cast_unsigned()),
                    z.wrapping_shr(shift.cast_unsigned()),
                    per_cell,
                );
                if x >= xmax {
                    break;
                }
                x += 1;
            }
            if z >= zmax {
                break;
            }
            z += 1;
        }
        let (mut cx, mut cz) = (0i32, 0i32);
        lot.get_location(&mut cx, &mut cz);
        let (cx, cz) = (cx.wrapping_shr(shift.cast_unsigned()), cz.wrapping_shr(shift.cast_unsigned()));
        Self::add_capacity_cell(lot, data, cx, cz, remainder);
        self.set_total_capacity(self.total_capacity().wrapping_add(total));
    }

    /// Maps zone types 1 through 9 to a type through a lookup table. Any other zone gives 0.
    pub fn convert_zone_to_type(zone: ZoneManager_ZoneType) -> i32 {
        let i = (zone.0.cast_signed()).wrapping_sub(1);
        if (i.cast_unsigned()) <= 8 { ZONE_TO_TYPE[i.wrap::<usize>()] } else { 0 }
    }

    /// Fills the construction profile. The first field is 4 for type 2, 1 for type 1, a table value indexed by purpose - 5 for type 3 (left unchanged when purpose - 5 is 4 or more, as unsigned), and 0 otherwise.
    /// Then sets f70, wealth, purpose, f75 and f76.
    pub fn get_construction_info(&self, p: &mut BuildingDevelopmentSimulator_ConstructionProfile) {
        match self.type_() {
            2 => p.zone_category = 4,
            1 => p.zone_category = 1,
            3 => {
                let i = self.purpose().wrapping_sub(5).cast_unsigned();
                if i < 4 {
                    p.zone_category = CONSTRUCTION_ZONE_BY_PURPOSE[i as usize];
                }
            }
            _ => p.zone_category = 0,
        }
        p.developer_f70 = self.construction_f4_70().cast_unsigned();
        p.wealth = self.wealth().cast_unsigned();
        p.purpose = self.purpose().cast_unsigned();
        p.density_min = self.density_min();
        p.density_max = self.density_max();
    }

    /// One term of `EstimateDesirability`: `(int)curve->GetOutputValue(value)` (cvttss2si).
    fn curve_term(curve: &Curve, value: impl FnOnce() -> f32) -> Option<i32> {
        let c = curve.borrow();
        let c = c.as_ref()?;
        let v = value();
        Some(cvtt_i32(curve_output(c, v)))
    }

    /// Estimates desirability at (x, z). Starts from the base desirability and adds each present curve's value at (x, z), in this order: land value (one of two sources, chosen by a flag, read as u8); a float land value curve; the three residential proximity curves (u8); the two commercial proximity curves (u8); an aura curve (u8); the four pollution curves (each on its pollution grid, u16); two float residential curves; the crime curve (u8); the traffic curve (u8); and two more aura curves (u8).
    /// Sums wrap around. The result is the low 16 bits, sign-extended. Grid values are read as unsigned bytes or words regardless of their declared type. The desirability map's tract shift is fetched and discarded.
    pub fn estimate_desirability(&self, x: i32, z: i32) -> i32 {
        let dmap = self.desirability_map.borrow().clone().expect("desirabilityMap null");
        let _ = dmap.get_tract_shift();
        let mut v = self.base_desirability.get();
        let add = |v: &mut i32, t: Option<i32>| {
            if let Some(t) = t {
                *v = v.wrapping_add(t);
            }
        };
        let lv = || ctx().land_value_sim();
        add(
            &mut v,
            Self::curve_term(&self.land_value_curve, || {
                let g = if self.use_intrinsic_land_value.get() == 0 {
                    lv().get_total_land_value_map()
                } else {
                    lv().get_intrinsic_land_value_map()
                };
                f32::from(g.expect("land value map null").get_cell_value(x, z))
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.slope_curve, || lv().get_slope_map().expect("slope map null").get_cell_value(x, z)),
        );
        let res = || ctx().residential_sim();
        for (curve, w) in [
            (&self.residential_proximity_curve_1, 1u32),
            (&self.residential_proximity_curve_2, 2),
            (&self.residential_proximity_curve_3, 3),
        ] {
            add(
                &mut v,
                Self::curve_term(curve, || {
                    f32::from(
                        res()
                            .get_proximity_map(BuildingOccupant_WealthType(w))
                            .expect("residential proximity map null")
                            .get_cell_value(x, z),
                    )
                }),
            );
        }
        for (curve, t) in
            [(&self.commercial_proximity_curve_a, 0x3320u32), (&self.commercial_proximity_curve_b, 0x3330)]
        {
            add(
                &mut v,
                Self::curve_term(curve, || {
                    f32::from(commercial_proximity_map(t).expect("commercial proximity map null").get_cell_value(x, z))
                }),
            );
        }
        let aura = || ctx().aura_sim();
        add(
            &mut v,
            Self::curve_term(&self.park_curve, || {
                f32::from(aura().get_park_map().expect("aura +0x70 null").get_cell_value(x, z).trunc::<u8>())
            }),
        );
        for i in 0..4usize {
            let curves = self.pollution_curves.borrow();
            if let Some(c) = curves[i].as_ref() {
                let g = ctx()
                    .pollution_sim()
                    .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                    .expect("null pollution grid");
                let val = f32::from(g.get_cell_value(x, z).cast_unsigned());
                v = v.wrapping_add(cvtt_i32(curve_output(c, val)));
            }
        }
        add(
            &mut v,
            Self::curve_term(&self.school_grade_curve, || {
                res().get_school_average_grade_map().expect("residential slot 39 null").get_cell_value(x, z)
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.hospital_grade_curve, || {
                res().get_hospital_average_grade_map().expect("residential slot 40 null").get_cell_value(x, z)
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.crime_curve, || {
                f32::from(ctx().crime_sim().get_crime_grid().expect("crimeGrid null").get_cell_value(x, z))
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.commercial_traffic_curve, || {
                f32::from(
                    ctx().traffic_sim().get_commercial_traffic_map().expect("traffic slot 9 null").get_cell_value(x, z),
                )
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.landmark_curve, || {
                f32::from(aura().get_landmark_map().expect("aura +0x78 null").get_cell_value(x, z).trunc::<u8>())
            }),
        );
        add(
            &mut v,
            Self::curve_term(&self.transient_aura_curve, || {
                f32::from(
                    aura().get_transient_aura_grid().expect("aura +0x68 null").get_cell_value(x, z).cast_unsigned(),
                )
            }),
        );
        i32::from(v.trunc::<i16>())
    }

    /// Writes version 1 as u16, a signed 32-bit value, the total capacity as u32, then the five grids in order. Returns true if the stream reports no error.
    pub fn write_stream(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        s.set_sint32(self.last_population_demand());
        s.set_uint32(self.total_capacity().cast_unsigned());
        let w = |g: Option<Rc<dyn Object>>| {
            ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        };
        w(self.zoned_cell_count_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        w(self.desirability_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        w(self.population_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        w(self.capacity_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        w(self.max_capacity_map.borrow().clone().map(|g| g as Rc<dyn Object>));
        !s.get_error()
    }

    /// Reads back what `write_stream` writes. Proceeds only for version 1, then reads the five grids in turn. Returns true if the stream reports no error.
    pub fn read_stream(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read_stream`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(version) });
        }
        self.set_last_population_demand(read_i32_checked(s)?);
        self.set_total_capacity(read_u32_checked(s)?.cast_signed());
        fn rd<T: framework::object::InterfaceId + ?Sized>(s: &dyn IStream, slot: &RefCell<Option<Rc<T>>>) -> bool {
            const { assert!(IID_SIM_GRID == T::IID) };
            let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let ok = g.is_some();
            *slot.borrow_mut() = g;
            ok
        }
        // A grid that fails to load fails the whole read instead of leaving an empty slot behind.
        let mut ok = true;
        ok &= rd(s, &self.zoned_cell_count_map);
        ok &= rd(s, &self.desirability_map);
        ok &= rd(s, &self.population_map);
        ok &= rd(s, &self.capacity_map);
        ok &= rd(s, &self.max_capacity_map);
        if !ok {
            return Err(LoadError::MissingRequiredObject("sim grid"));
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Shuts the growth developer down. Returns true if it was never initialized.
    /// Otherwise it clears the initialized flag and removes this agent from the global city's simulator (not the cached city). It unregisters the two notifications and releases the message service, frees the iterator, shuts down and releases the six grids, and releases the eight held references in a fixed order. Finally it deletes the curves and the four pollution curves.
    /// The cached curve pointer is cleared like the others, so `estimate_desirability` cannot use a dangling pointer after shutdown.
    pub fn shutdown_impl(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        if let Some(sim) = ctx().city().get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let t = self.target();
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        *self.scan_iterator_mut() = None;
        macro_rules! drop_grid {
            ($f:ident) => {{
                let g = self.$f.borrow_mut().take();
                if let Some(g) = g {
                    g.shutdown();
                }
            }};
        }
        drop_grid!(zoned_cell_count_map);
        drop_grid!(working_desirability_map);
        drop_grid!(desirability_map);
        drop_grid!(population_map);
        drop_grid!(capacity_map);
        drop_grid!(max_capacity_map);
        drop(self.property_holder.borrow_mut().take());
        drop(self.source_demand.borrow_mut().take());
        drop(self.building_development_sim.borrow_mut().take());
        drop(self.land_value_sim.borrow_mut().take());
        drop(self.traffic_sim.borrow_mut().take());
        drop(self.zone_manager.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        for c in [
            &self.land_value_curve,
            &self.slope_curve,
            &self.residential_proximity_curve_1,
            &self.residential_proximity_curve_2,
            &self.residential_proximity_curve_3,
            &self.commercial_proximity_curve_a,
            &self.commercial_proximity_curve_b,
            &self.park_curve,
            &self.school_grade_curve,
            &self.hospital_grade_curve,
            &self.crime_curve,
            &self.trip_length_curve,
            &self.commercial_traffic_curve,
            &self.landmark_curve,
            &self.transient_aura_curve,
        ] {
            *c.borrow_mut() = None;
        }
        for c in self.pollution_curves.borrow_mut().iter_mut().take(4) {
            *c = None;
        }
        true
    }
}

/// Set the first time init runs.
pub static STATIC_INITIALIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The grid is allocated inline, with its type's vtables and CLSID set, its vector zeroed, its
/// count set to 1 and its initialized flag set to 1; then the tract size is set directly and the
/// instance ID is set to the given ID. As in `new_grid_i8` in `aura_simulator.rs`: `AddRef` and
/// Init do the counting and the flag.
fn new_grid<T: ::av_lib::sim_grid::SimGridValue + 'static>(size: u8, instance: u32) -> Rc<dyn SimGridInterface<T>>
where
    ::av_lib::sim_grid::SimGrid<T>: SimGridInterface<T>,
{
    let g = ::av_lib::sim_grid::SimGrid::<T>::new();
    framework::refcount::add_ref(&*g); // Takes a reference on the grid. The grid shuts down when its last reference is released.
    SimGridInterface::init(&*g);
    let g: Rc<dyn SimGridInterface<T>> = g;
    g.set_tract_size(i32::from(size));
    g.set_instance_id(instance);
    g
}

/// `SL::spMS2` of the av_iface.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The lot from `GetUnknown` of message 0xe8bda2e7 (the original uses the pointer as a
/// lot, without a query), as in `port_developer.rs`.
fn msg_lot(msg: &MessageRef) -> Option<Rc<dyn LotInterface>> {
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
}

/// The calls the message handler makes to the class's own methods, injectable for testing.
pub enum GrowthMessageCall<'a> {
    /// Updates the maximum capacity over the given rectangle.
    UpdateMaxCapacity(&'a GridRect<i32>),
    /// Runs the idle update with an unsigned value.
    DoIdle(u32),
    /// Adds or removes a lot's population for a building (true adds, false removes).
    UpdatePopulationCount(&'a Rc<dyn LotInterface>, u32, bool),
}

impl GrowthDeveloper {
    /// Returns true if already started. Otherwise marks static initialization and fetches any missing dependencies in order: the city, the building development simulator, the city's occupant manager, the zone manager, the land value simulator and the traffic simulator. Each is referenced. If one is missing, returns false at once.
    /// Keeps the property holder (referenced; a null holder is not handled). Reads the subtype as a u32, then creates any missing grids: a u8 grid, three i16 grids (the second, desirability and population), and two u16 grids (capacity and max capacity), each with an ID derived from the subtype. Zeroes a counter, creates the iterator if missing, and reads the tunable values. If the message service is not yet set, stores it (false if null) and registers the two notifications.
    /// If the simulator is null, returns false. Otherwise registers this as an agent (kind 10, priority 2) and another agent (kind 4, priority 2), sets the initialized flag and returns true.
    pub fn init_impl(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        if self.initialized() {
            return true;
        }
        STATIC_INITIALIZED.store(true, std::sync::atomic::Ordering::Relaxed);
        macro_rules! fill {
            ($f:ident, $get:expr) => {
                if self.$f.borrow().is_none() {
                    let v = $get;
                    *self.$f.borrow_mut() = v.clone();
                    if v.is_none() {
                        return false;
                    }
                }
            };
        }
        fill!(city, ctx().try_city());
        fill!(building_development_sim, ctx().try_building_development_sim());
        fill!(occupant_manager, ctx().city().get_occupant_manager());
        fill!(zone_manager, ctx().try_zone_manager());
        fill!(land_value_sim, ctx().try_land_value_sim());
        fill!(traffic_sim, ctx().try_traffic_sim());
        let holder = holder.expect("cISCPropertyHolder null (the original falls into AddRef)").clone();
        *self.property_holder.borrow_mut() = Some(holder.clone());
        if let Some(sub) = prop_u32(&*holder, PROP_SUB_TYPE) {
            self.set_sub_type(sub.cast_signed());
        }
        let ts = self.tract_size();
        let id = |k: u32| k.wrapping_add(self.sub_type().cast_unsigned());
        if self.zoned_cell_count_map.borrow().is_none() {
            *self.zoned_cell_count_map.borrow_mut() = Some(new_grid::<u8>(ts, id(0x0100_0000)));
        }
        if self.working_desirability_map.borrow().is_none() {
            *self.working_desirability_map.borrow_mut() = Some(new_grid::<i16>(ts, id(0x0210_0000)));
        }
        if self.desirability_map.borrow().is_none() {
            *self.desirability_map.borrow_mut() = Some(new_grid::<i16>(ts, id(0x0200_0000)));
        }
        if self.population_map.borrow().is_none() {
            *self.population_map.borrow_mut() = Some(new_grid::<i16>(ts, id(0x0300_0000)));
        }
        if self.capacity_map.borrow().is_none() {
            *self.capacity_map.borrow_mut() = Some(new_grid::<u16>(ts, id(0x0500_0000)));
        }
        if self.max_capacity_map.borrow().is_none() {
            *self.max_capacity_map.borrow_mut() = Some(new_grid::<u16>(ts, id(0x0600_0000)));
        }
        self.set_map_update_state(0);
        if self.scan_iterator_ref().is_none() {
            *self.scan_iterator_mut() = Some(Box::new(GrowthScanIterator::default()));
        }
        self.read_simulator_tunable_values();
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2();
            *self.ms2.borrow_mut() = ms2.clone();
            let Some(ms2) = ms2 else { return false };
            let t = self.target();
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        let Some(sim) = ctx().try_simulator() else { return false };
        let name = EngineString::from_str("cSC4GrowthDeveloper");
        let t = self.target();
        sim.add_agent(Some(&t), 10, &name, 2);
        sim.add_agent(Some(&t), 4, &name, 2);
        self.set_initialized(true);
        true
    }

    /// Handles an incoming message by dispatching it to the class's own methods.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        self.do_message_with(msg, |c| match c {
            GrowthMessageCall::UpdateMaxCapacity(r) => self.update_max_capacity(r),
            GrowthMessageCall::DoIdle(ms) => self.do_idle(ms),
            GrowthMessageCall::UpdatePopulationCount(lot, b, add) => self.update_population_count(&**lot, b, add),
        })
    }

    /// Dispatches by message type, calling the class's own methods:
    /// - 0x07699455: updates the max capacity over the rectangle whose address is passed in data 2.
    /// - 0x6695681a: idle update with data 3.
    /// - 0xe8bda2e7: takes the lot and data 1 to 4. Does nothing if the lot's wealth differs from data 4, or if ((data1 & 0xfe) == 2) equals ((data2 & 0xfe) == 2). If data 3 is nonzero, updates the lot's population with data 3, adding when (data2 & 0xfe) == 2. Otherwise only queries the lot's building type and discards the result.
    /// - 0x66956814: idle update with 5. Then returns false if the stored deadline is nonzero and earlier than the simulation date number minus a stored offset (unsigned).
    ///   All other messages return true.
    pub fn do_message_with(&self, msg: &MessageRef, mut call: impl FnMut(GrowthMessageCall<'_>)) -> bool {
        match_msg!(msg {
            msg::ZoneChange(_) => {
                // GetVoid2: the sender's CellRegion<int>, typed (`av_api::zone_change_region`).
                let holder = av_iface::zone_change_region(msg::AsMessage2::as_message2(&**msg))
                    .expect("GetVoid2 null (read unchecked after)");
                let bounds = holder.region().bounds;
                call(GrowthMessageCall::UpdateMaxCapacity(&bounds));
            }
            msg::Idle(_) => call(GrowthMessageCall::DoIdle(
                <msg::Idle as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().budget_ms,
            )),
            msg::LotStateChanged(_) => {
                let lot = msg_lot(msg);
                let d1 = msg.get_data(1);
                let d2 = msg.get_data(2);
                let d3 = <msg::LotStateChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().data3;
                let d4 = <msg::LotStateChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().data4;
                if self.wealth().cast_unsigned() != d4 {
                    return true;
                }
                let new_living = (d2.trunc::<u32>() & 0xfe) == 2;
                if ((d1.trunc::<u32>() & 0xfe) == 2) == new_living {
                    return true;
                }
                let lot = lot.expect("GetIGZUnknown null (the original crashes)");
                if d3 != 0 {
                    call(GrowthMessageCall::UpdatePopulationCount(&lot, d3, new_living));
                } else {
                    lot.get_building_type(true);
                }
            }
            msg::Daily(_) => {
                call(GrowthMessageCall::DoIdle(5));
                let f178 = self.map_update_state().cast_unsigned();
                if f178 != 0 {
                    let sim = ctx().simulator();
                    let now = (sim.get_sim_date_number().cast_unsigned())
                        .wrapping_sub(self.update_start_date().cast_unsigned());
                    if f178 < now {
                        return false;
                    }
                }
            }
            _ => {}
        });
        true
    }
}

/// Looks up the commercial proximity map for this type in the commercial simulator.
fn commercial_proximity_map(t: u32) -> Option<Rc<dyn SimGridInterface<u8>>> {
    ctx().commercial_sim().get_proximity_map(BuildingDevelopmentSimulator_DeveloperType(t))
}

/// Orders items by desirability: the item with the higher desirability at its position sorts first (signed comparison). The desirability grid's data is set before sorting and is the map here.
pub fn compare_desirability(
    map: &[Vec<Cell<i16>>],
    a: &GrowthDeveloper_GrowthItem,
    b: &GrowthDeveloper_GrowthItem,
) -> bool {
    map[a.x.wrap::<usize>()][a.z.wrap::<usize>()].get() > map[b.x.wrap::<usize>()][b.z.wrap::<usize>()].get()
}

/// Orders items by a pseudo-random key. Each item gets its own random generator seeded from its position xor the seed mask. Its first unsigned draw is the key, and higher keys sort first. The seed mask is a parameter here.
pub fn compare_randomize(seed_mask: u32, a: &GrowthDeveloper_GrowthItem, b: &GrowthDeveloper_GrowthItem) -> bool {
    let seed = |i: &GrowthDeveloper_GrowthItem| {
        (i.x.wrapping_shl(4).wrapping_add(i.z.wrapping_shl(20)).cast_unsigned()) ^ seed_mask
    };
    let va = Random::new(seed(a)).random_uint32_uniform_raw();
    let vb = Random::new(seed(b)).random_uint32_uniform_raw();
    va > vb
}

/// Value types of `ProcessTwoGridsWithCallback`'s source grid: how a whole source tract is handed
/// down (finer target) and how source tracts are summed (coarser target).
pub trait TwoGridValue: Copy {
    /// Finer target: the value given for every target tract inside one source tract.
    fn spread(self) -> Self;
    /// Coarser target: the running 32-bit sum.
    fn accumulate(acc: i32, v: Self) -> i32;
    /// Coarser target: `(sum >> d) >> d` converted back.
    fn from_average(avg: i32) -> Self;
}

impl TwoGridValue for u8 {
    fn spread(self) -> Self {
        self
    }
    /// Adds the value, zero-extended from a byte, to the accumulator.
    fn accumulate(acc: i32, v: Self) -> i32 {
        acc.wrapping_add(i32::from(v))
    }
    /// Converts an average back to a byte, keeping the low 8 bits unsigned.
    fn from_average(avg: i32) -> Self {
        avg.trunc::<u8>()
    }
}

impl TwoGridValue for i8 {
    fn spread(self) -> Self {
        self
    }
    /// Adds the value, sign-extended from a byte, to the accumulator.
    fn accumulate(acc: i32, v: Self) -> i32 {
        acc.wrapping_add(i32::from(v))
    }
    /// Converts an average back to a byte, keeping the low 8 bits signed.
    fn from_average(avg: i32) -> Self {
        avg.trunc::<i8>()
    }
}

impl TwoGridValue for i16 {
    /// Two-grid callback for signed 16-bit values: the value is passed on unchanged.
    fn spread(self) -> Self {
        self
    }
    /// Adds the value, sign-extended from 16 bits, to the accumulator.
    fn accumulate(acc: i32, v: Self) -> i32 {
        acc.wrapping_add(i32::from(v))
    }
    /// Converts an average back to 16 bits, keeping the low 16 bits signed.
    fn from_average(avg: i32) -> Self {
        avg.trunc::<i16>()
    }
}

impl TwoGridValue for f32 {
    /// The source value is truncated to an integer.
    fn spread(self) -> Self {
        cvtt_i32(self).to_f32_lossy()
    }
    /// The sum is computed in float and truncated back to an integer at every step.
    fn accumulate(acc: i32, v: Self) -> i32 {
        cvtt_i32(acc.to_f32_lossy() + v)
    }
    /// Converts the integer average to a float.
    fn from_average(avg: i32) -> Self {
        avg.to_f32_lossy()
    }
}

/// Walks a source grid and a target grid whose tracts may have different shifts, calling `cb` to combine values. The `void*` user data is whatever `cb` captures.
/// Reads the shift, dimensions and data of the target grid, then of the source grid.
/// Same shift: `cb` is called once per target cell with the matching source cell.
/// Finer target (d = source shift - target shift > 0): each source tract is visited (x outer, z inner) and `cb` is called on each of its 2^d x 2^d target tracts with `spread(src)`.
/// Coarser target (d = target shift - source shift): each target tract gets `from_average((sum >> d) >> d)` of its source tracts, summed in x-outer, z-inner order.
pub fn process_two_grids_with_callback<T: TwoGridValue + 'static>(
    dst: &dyn SimGridInterface<i16>,
    src: &dyn SimGridInterface<T>,
    mut cb: impl FnMut(&mut i16, T),
) {
    let dshift = dst.get_tract_shift();
    let dcx = dst.get_tract_count_x();
    let dcz = dst.get_tract_count_z();
    let dptr = dst.get_grid_data();
    let sshift = src.get_tract_shift();
    let scx = src.get_tract_count_x();
    let scz = src.get_tract_count_z();
    let sptr = src.get_grid_data();
    let d = &dptr;
    let s = &sptr;
    // The reported counts must not exceed the grid data actually present.
    fn fit<C>(cx: i32, cz: i32, rows: &[Vec<Cell<C>>]) -> (i32, i32) {
        (cx.min(rows.len() as i32), cz.min(rows.first().map_or(0, |r| r.len()) as i32))
    }
    let (dcx, dcz) = fit(dcx, dcz, &dptr[..]);
    let (scx, scz) = fit(scx, scz, &sptr[..]);
    let mut apply = |cell: &Cell<i16>, v: T| {
        let mut t = cell.get();
        cb(&mut t, v);
        cell.set(t);
    };
    let diff = dshift.wrapping_sub(sshift);
    if diff == 0 {
        for x in 0..dcx.min(scx).max(0).wrap::<usize>() {
            for z in 0..dcz.min(scz).max(0).wrap::<usize>() {
                apply(&d[x][z], s[x][z].get());
            }
        }
        return;
    }
    if dshift <= sshift {
        if scx <= 0 {
            return;
        }
        let up = u32::from(sshift.wrapping_sub(dshift).trunc::<u8>());
        let mut sx: u32 = 0;
        loop {
            if scz > 0 {
                let x0 = (sx.cast_signed()).wrapping_shl(up);
                let x1 = (sx.cast_signed()).wrapping_add(1).wrapping_shl(up);
                let mut sz: u32 = 0;
                loop {
                    let z0 = (sz.cast_signed()).wrapping_shl(up);
                    let z1 = (sz.cast_signed()).wrapping_add(1).wrapping_shl(up);
                    if x0 < x1 {
                        let val = s[sx as usize][sz as usize].get().spread();
                        let mut x = x0;
                        loop {
                            if z0 < z1 {
                                for z in z0..z1 {
                                    apply(&d[x.wrap::<usize>()][z.wrap::<usize>()], val);
                                }
                            }
                            x = x.wrapping_add(1);
                            if x == x1 {
                                break;
                            }
                        }
                    }
                    sz += 1;
                    if sz == scz.cast_unsigned() {
                        break;
                    }
                }
            }
            if sx + 1 == scx.cast_unsigned() {
                return;
            }
            sx += 1;
        }
    }
    let down = diff.cast_unsigned();
    for x in 0..dcx.max(0) {
        for z in 0..dcz.max(0) {
            let (x0, x1) = (x.wrapping_shl(down), x.wrapping_add(1).wrapping_shl(down));
            let (z0, z1) = (z.wrapping_shl(down), z.wrapping_add(1).wrapping_shl(down));
            let mut sum = 0i32;
            let mut sx = x0;
            while sx < x1 {
                for sz in z0..z1 {
                    sum = T::accumulate(sum, s[sx.wrap::<usize>()][sz.wrap::<usize>()].get());
                }
                sx += 1;
            }
            let avg = sum.wrapping_shr(down).wrapping_shr(down);
            apply(&d[x.wrap::<usize>()][z.wrap::<usize>()], T::from_average(avg));
        }
    }
}

/// Adds the curve's output for `v` (cast to float, result truncated to int) to `out`; the accumulation is 16-bit.
pub fn add_curve_u8(out: &mut i16, v: u8, curve: &ResponseCurve) {
    *out = out.wrapping_add(cvtt_i32(curve_output(curve, f32::from(v))).trunc::<i16>());
}

pub fn add_curve_f32(out: &mut i16, v: f32, curve: &ResponseCurve) {
    *out = out.wrapping_add(cvtt_i32(curve_output(curve, v)).trunc::<i16>());
}

/// The signed 16-bit value is widened and converted to float before the curve is applied.
pub fn add_curve_i16(out: &mut i16, v: i16, curve: &ResponseCurve) {
    *out = out.wrapping_add(cvtt_i32(curve_output(curve, f32::from(v))).trunc::<i16>());
}

pub fn add_curve_i8(out: &mut i16, v: i8, curve: &ResponseCurve) {
    *out = out.wrapping_add(cvtt_i32(curve_output(curve, f32::from(v))).trunc::<i16>());
}

impl Drop for GrowthDeveloper {
    /// Frees the vectors, the occupant list and the two maps; here this is just the fields' automatic drop.
    fn drop(&mut self) {}
}

impl Object for GrowthDeveloper {
    // Interface lookup: IDs 1 and 0xe7cdd662 return this, 0xe4fda3d4 returns a part of this object,
    // and 0x452294aa returns another part of it; a successful lookup adds a reference.
    // Increments the reference count.
    // Decrements the count and returns it while it is at least 2 (compared as signed). Otherwise this is the last reference: it shuts down, deletes the object and returns 0.
    framework::interfaces! { GrowthDeveloper [ref_count signed => GrowthDeveloper::shutdown_impl] {
        dyn Serializable,
        dyn GrowthDeveloperInterface,
        dyn Object,
        dyn MessageTarget2Interface,
        struct GrowthDeveloper,
    } }
}

/// This ID exists only in Avenue, not in the original binary: it identifies the concrete growth developer interface
/// (see its interface lookup). Code that reads this class's own state asks for it by `query`;
/// the original holds the concrete pointer directly.
pub const IID_PORT_GROWTH_DEVELOPER: u32 = 0xffff_0d42;
impl framework::object::InterfaceId for GrowthDeveloper {
    const IID: u32 = IID_PORT_GROWTH_DEVELOPER;
}
framework::role_slot!(GrowthDeveloper);

impl MessageTarget2Interface for GrowthDeveloper {
    /// Handles incoming messages, reached through the message target interface.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Serializable for GrowthDeveloper {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_stream(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_stream(s)
    }
    framework::gzclsid! {
        return CLSID_GROWTH_DEVELOPER
    }
}

impl GrowthDeveloperInterface for GrowthDeveloper {
    /// Initialises the developer from a property holder.
    fn init(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        self.init_impl(property_holder)
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the developer's type.
    fn get_type(&self) -> i32 {
        self.type_()
    }
    /// Returns the sub-type.
    fn get_sub_type(&self) -> i32 {
        self.sub_type()
    }
    /// Returns the purpose.
    fn get_purpose(&self) -> i32 {
        self.purpose()
    }
    /// Returns the wealth.
    fn get_wealth(&self) -> i32 {
        self.wealth()
    }
    fn get_construction_info(&self, out_construction_profile: &mut BuildingDevelopmentSimulator_ConstructionProfile) {
        GrowthDeveloper::get_construction_info(self, out_construction_profile);
    }
    /// Returns true when the list state value is less than 17, compared as signed.
    fn growth_and_decline_lists_are_valid(&self) -> bool {
        self.map_update_state() < 17
    }
    /// Returns a copy of the growth list.
    fn get_growth_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        self.growth_list_ref().clone()
    }
    /// Returns a copy of the decline list.
    fn get_decline_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        self.decline_list_ref().clone()
    }
    /// Returns the desirability map, if set.
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        self.desirability_map.borrow().clone()
    }
    /// Returns the capacity map, if set.
    fn get_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        self.capacity_map.borrow().clone()
    }
    /// Returns the population map, if set.
    fn get_population_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        self.population_map.borrow().clone()
    }
    /// Returns the max capacity map, if set.
    fn get_max_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        self.max_capacity_map.borrow().clone()
    }
    /// Returns the total capacity.
    fn get_total_capacity(&self) -> i32 {
        self.total_capacity()
    }
    /// Returns the source demand, if set.
    fn get_source_demand(&self) -> Option<Rc<dyn DemandInterface>> {
        self.source_demand.borrow().clone()
    }
    /// Returns the power supply cap, zero-extended to 32 bits.
    fn get_power_supply_cap(&self) -> i32 {
        i32::from(self.power_supply_cap())
    }
    /// Returns the water supply cap.
    fn get_water_supply_cap(&self) -> i32 {
        i32::from(self.water_supply_cap())
    }
    /// Returns the fire coverage cap.
    fn get_fire_coverage_cap(&self) -> i32 {
        i32::from(self.fire_coverage_cap())
    }
    /// Returns the park cap.
    fn get_park_cap(&self) -> i32 {
        i32::from(self.park_cap())
    }
    /// Returns the desirability threshold.
    fn get_desirability_threshold(&self) -> i32 {
        self.desirability_threshold()
    }
    /// Looks up the abandonment threshold for the density type; if absent, inserts and returns 0.0.
    fn get_abandonment_threshold(&self, density_type: BuildingOccupant_DensityType) -> f32 {
        *self.abandonment_thresholds_mut().entry(density_type.0).or_insert(0.0)
    }
    /// Returns the monopoly use.
    fn get_monopoly_use(&self) -> i32 {
        self.monopoly_use()
    }
    /// Returns a copy of the style percentages.
    fn get_style_percentages(&self) -> BTreeMap<u32, Percentage> {
        self.style_percentages_ref().clone()
    }
    /// Starts a map update by setting the update state to 1, but only if it is currently 0.
    fn start_map_update(&self) {
        if self.map_update_state() != 0 {
            return;
        }
        self.set_map_update_state(1);
    }
    /// Returns whether the map update has finished.
    fn is_map_update_finished(&self) -> bool {
        self.map_update_state() == 0
    }
    fn estimate_desirability(&self, first_value: i32, second_value: i32) -> i32 {
        GrowthDeveloper::estimate_desirability(self, first_value, second_value)
    }
    /// Returns the subjective threshold pair for an index. A negative index gives (-4, 20); otherwise the values are looked up per index, with -4 and 20 used past the end of each list.
    fn get_subjective_thresholds(&self, index: i32, out_low: &mut i32, out_high: &mut i32) {
        if index < 0 {
            *out_low = -4;
            *out_high = 20;
            return;
        }
        let i = index.wrap::<usize>();
        *out_low = self.subjective_low_ref().get(i).copied().unwrap_or(-4);
        *out_high = self.subjective_high_ref().get(i).copied().unwrap_or(20);
    }
    /// Handles messages from the old message interface, which only carries type and data 1..3. These are copied into a standard message. Data 4 and the unknown-object pointer only arrive via the message target path used by the message server.
    fn do_message(&self, message: Option<&Rc<dyn av_iface::Message2>>) -> bool {
        let m = message.expect("message null (the original dereferences it)");
        let msg = framework::message2::StandardMessage::with_type(m.get_type());
        use framework::message2::Message2 as _;
        msg.set_data(1, m.get_data1());
        msg.set_data(2, m.get_data2());
        msg.set_data(3, m.get_data3());
        let msg: MessageRef = msg;
        self.do_message_impl(&msg)
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_stream(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_stream(istream)
    }
    /// Returns the class identifier 0x990c138.
    fn get_gzclsid(&self) -> i32 {
        CLSID_GROWTH_DEVELOPER.cast_signed()
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-30: ReadSimulatorTunableValues, DoIdle, UpdateMaxCapacity.
// ---------------------------------------------------------------------------------------------

/// Property IDs read when loading the simulator's tunable values.
pub const PROP_SUB_TYPE: u32 = 0x21;
pub const PROP_TYPE: u32 = 0x87cd_6300;
pub const PROP_SOURCE_DEMAND: u32 = 0x87cd_6301;
pub const PROP_TRACT_SIZE: u32 = 0x87cd_6310;
pub const PROP_WEALTH: u32 = 0x87cd_6330;
pub const PROP_PURPOSE: u32 = 0x87cd_6332;
pub const PROP_DENSITY_RANGE: u32 = 0x87cd_6333;
pub const PROP_F77: u32 = 0x87cd_633f;
/// The curve properties, in the original's order, with the member each one fills.
pub const PROP_CURVE_F78: u32 = 0x87cd_6340;
pub const PROP_CURVE_F80: u32 = 0x87cd_6398;
pub const PROP_CURVE_FA8: u32 = 0x87cd_6343;
pub const PROP_CURVE_FB0: u32 = 0x87cd_6344;
pub const PROP_CURVE_FB8: u32 = 0x87cd_6345;
pub const PROP_CURVE_FC0: u32 = 0x87cd_6391;
pub const PROP_CURVE_FC8: u32 = 0x87cd_6392;
pub const PROP_CURVE_FA0: u32 = 0x87cd_6341;
/// The four pollution curves: 0x87cd634b + type.
pub const PROP_CURVE_POLLUTION: u32 = 0x87cd_634b;
pub const PROP_CURVE_FD0: u32 = 0x87cd_6348;
pub const PROP_CURVE_FD8: u32 = 0x87cd_6349;
pub const PROP_CURVE_FE0: u32 = 0x87cd_634a;
pub const PROP_CURVE_FE8: u32 = 0x87cd_6347;
pub const PROP_CURVE_FF0: u32 = 0x87cd_6346;
pub const PROP_CURVE_FF8: u32 = 0x87cd_6399;
pub const PROP_CURVE_F100: u32 = 0x87cd_6397;
pub const PROP_F108: u32 = 0x87cd_6357;
pub const PROP_DESIRABILITY_THRESHOLD: u32 = 0x87cd_6355;
pub const PROP_F110: u32 = 0x87cd_6354;
pub const PROP_F114: u32 = 0x87cd_6356;
/// Count of the stage curves (`stage_curves`) and the first of them (0x87cd6361 + i).
pub const PROP_STAGE_CURVE_COUNT: u32 = 0x87cd_6360;
pub const PROP_STAGE_CURVE: u32 = 0x87cd_6361;
pub const PROP_POWER_SUPPLY_CAP: u32 = 0x87cd_6373;
pub const PROP_WATER_SUPPLY_CAP: u32 = 0x87cd_6370;
pub const PROP_FIRE_COVERAGE_CAP: u32 = 0x87cd_6371;
pub const PROP_PARK_CAP: u32 = 0x87cd_6372;
pub const PROP_ABANDONMENT_THRESHOLDS: u32 = 0x87cd_6380;
pub const PROP_MONOPOLY_USE: u32 = 0x87cd_6381;
pub const PROP_STYLE_PERCENTAGES: u32 = 0x87cd_63a0;
pub const PROP_SUBJECTIVE_LOW: u32 = 0xcab1_ce3a;
pub const PROP_SUBJECTIVE_HIGH: u32 = 0xcab1_ce3c;
/// Default abandonment threshold of the three densities (`movl $0x3e4ccccd`: 0.2f).
pub const DEFAULT_ABANDONMENT_THRESHOLD: f32 = 0.2;
/// `GetDemand`'s second argument for the source demand (0x20000).
pub const SOURCE_DEMAND_FLAGS: u32 = 0x2_0000;
/// `DoIdle` state 15: the special-building properties (developer subtypes, then three floats per
/// subtype: radius effect, radius, falloff).
pub const PROP_SPECIAL_BUILDING_SUBTYPES: u32 = 0x4a5f_7c4b;
pub const PROP_SPECIAL_BUILDING_EFFECTS: u32 = 0x4a5f_7315;

/// Timer history for set-occupancy. Its one-time guard initialises it to interval 1024, trend 0.
pub static TIMER_HISTORY_SET_OCCUPANCY: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory {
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

/// Drops the dynamic limit timer at the end of `DoIdle`. The shared implementation lives in `land_value_simulator.rs`, where the count field is checked against the history field.
fn dynamic_limit_timer_drop(t: &mut crate::land_value_simulator::DynamicLimitTimer) {
    crate::land_value_simulator::dynamic_limit_timer_drop(t);
}

/// Signature of the radius-effect helper that the `DoIdle` state 15 step calls.
/// #[`allow(clippy::too_many_arguments)`]
#[allow(clippy::too_many_arguments)]
pub fn add_radius_effect(grid: &[Vec<Cell<i16>>], count_x: i32, count_z: i32, x: i32, z: i32, a: f32, b: f32, c: f32) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_i16(grid, count_x, count_z, x, z, a, b, c);
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, unsigned int&).
fn prop_u32(h: &dyn PropertyHolderInterface, id: u32) -> Option<u32> {
    let p = h.get_property(id)?;
    let mut v = 0u32;
    (p.get_property_value().get_val_uint32(&mut v) & 0xff != 0).then_some(v)
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, unsigned char&).
fn prop_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    h.get_property(id).is_some_and(|p| p.get_property_value().get_val_uint8(out) & 0xff != 0)
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, bool&).
fn prop_bool(h: &dyn PropertyHolderInterface, id: u32, out: &mut bool) -> bool {
    h.get_property(id).is_some_and(|p| p.get_property_value().get_val_bool(out) & 0xff != 0)
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, int&).
fn prop_i32(h: &dyn PropertyHolderInterface, id: u32) -> Option<i32> {
    let mut out = 0i32;
    let p = h.get_property(id)?;
    (p.get_property_value().get_val_sint32(&mut out) & 0xff != 0).then_some(out)
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, `std::vector`<int>&):
/// the vector gets `GetCount()` values from `RefSint32()`.
fn prop_i32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<i32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    *out = var.sint32_values();
    true
}

/// Loads one curve member of `read_simulator_tunable_values`: without the property the curve is deleted.
/// With the property, the curve is created when missing and filled from the property's data.
fn load_curve(slot: &mut Option<Box<ResponseCurve>>, h: &dyn PropertyHolderInterface, id: u32) {
    match h.get_property(id) {
        None => *slot = None,
        Some(p) => {
            let c = slot.get_or_insert_with(|| Box::new(ResponseCurve::new()));
            c.set_response_curve_data_from_property(Some(&*p));
        }
    }
}

/// The source grid of one `AddCurve` state, run through a two-grid callback on
/// `working_desirability_map`.
fn add_curve_grid<T: TwoGridValue + 'static>(
    dst: &dyn SimGridInterface<i16>,
    src: Option<Rc<dyn SimGridInterface<T>>>,
    curve: &ResponseCurve,
    add: fn(&mut i16, T, &ResponseCurve),
) {
    let src = src.expect("source grid null (the original crashes)");
    process_two_grids_with_callback(dst, &*src, |o, v| add(o, v, curve));
}

impl GrowthDeveloper {
    /// Reads the simulator's tunable values from the property holder:
    /// subtype (u32, 33), type (u8), and the source demand (u32 id). The old source demand is released, then looked up from the demand simulator with `GetDemand(id, 0x20000)`.
    /// tract size (u8), wealth and purpose (u8), and the density range (`RefUint8()` entries 0 and 1, stored in the density min and max fields).
    /// a bool flag (defaults to 0 first).
    /// the eighteen curves, each deleted when its property is absent.
    /// the desirability threshold (int, defaults to 80 first), then a second int that is the threshold when absent, then a bool.
    /// the stage curves: the list is emptied and resized to the u8 count (defaults to 0 first). A missing curve gets the single point (0, 0).
    /// the four caps (u8).
    /// the abandonment thresholds: 0.2 for densities 1 to 3, or three floats from a fixed table.
    /// monopolyUse (u8, clamped to 1).
    /// the style percentages: cleared, then filled from pairs of id and value * 0.01f.
    /// the two subjective threshold vectors.
    /// Returns the last `GetPropertyValue` result.
    pub fn read_simulator_tunable_values(&self) -> bool {
        let holder = self.property_holder.borrow().clone().expect("+0x58 null (the original crashes)");
        let h = holder.as_ref();
        if let Some(u) = prop_u32(h, PROP_SUB_TYPE) {
            self.set_sub_type(u.cast_signed());
        }
        let mut b: u8 = 0;
        if prop_u8(h, PROP_TYPE, &mut b) {
            self.set_type_(i32::from(b));
        }
        if let Some(id) = prop_u32(h, PROP_SOURCE_DEMAND) {
            // The old demand's Release, then the AddRef'd GetDemand.
            self.source_demand.borrow_mut().take();
            let d = ctx().demand_sim().get_demand(id, SOURCE_DEMAND_FLAGS);
            *self.source_demand.borrow_mut() = d;
        }
        let mut ts: u8 = 0;
        if prop_u8(h, PROP_TRACT_SIZE, &mut ts) {
            // The tract size is a shift-based grid unit: zero or a non power of two would corrupt the grids.
            if ts == 0 || !ts.is_power_of_two() {
                return false;
            }
            self.set_tract_size(ts);
        }
        let mut w: u8 = 0;
        if prop_u8(h, PROP_WEALTH, &mut w) {
            self.set_wealth(i32::from(w));
        }
        let mut pu: u8 = 0;
        if prop_u8(h, PROP_PURPOSE, &mut pu) {
            self.set_purpose(i32::from(pu));
        }
        if let Some(p) = h.get_property(PROP_DENSITY_RANGE) {
            let r = p.get_property_value().uint8_values();
            // The count is not checked: a short array reads as 0.
            self.set_density_min(r.first().copied().unwrap_or_default());
            self.set_density_max(r.get(1).copied().unwrap_or_default());
        }
        let mut f77 = false;
        prop_bool(h, PROP_F77, &mut f77);
        self.use_intrinsic_land_value.set(u8::from(f77));
        load_curve(&mut self.land_value_curve.borrow_mut(), h, PROP_CURVE_F78);
        load_curve(&mut self.slope_curve.borrow_mut(), h, PROP_CURVE_F80);
        load_curve(&mut self.residential_proximity_curve_1.borrow_mut(), h, PROP_CURVE_FA8);
        load_curve(&mut self.residential_proximity_curve_2.borrow_mut(), h, PROP_CURVE_FB0);
        load_curve(&mut self.residential_proximity_curve_3.borrow_mut(), h, PROP_CURVE_FB8);
        load_curve(&mut self.commercial_proximity_curve_a.borrow_mut(), h, PROP_CURVE_FC0);
        load_curve(&mut self.commercial_proximity_curve_b.borrow_mut(), h, PROP_CURVE_FC8);
        load_curve(&mut self.park_curve.borrow_mut(), h, PROP_CURVE_FA0);
        for i in 0..4usize {
            load_curve(&mut self.pollution_curves.borrow_mut()[i], h, PROP_CURVE_POLLUTION + i.trunc::<u32>());
        }
        load_curve(&mut self.school_grade_curve.borrow_mut(), h, PROP_CURVE_FD0);
        load_curve(&mut self.hospital_grade_curve.borrow_mut(), h, PROP_CURVE_FD8);
        load_curve(&mut self.crime_curve.borrow_mut(), h, PROP_CURVE_FE0);
        load_curve(&mut self.trip_length_curve.borrow_mut(), h, PROP_CURVE_FE8);
        load_curve(&mut self.commercial_traffic_curve.borrow_mut(), h, PROP_CURVE_FF0);
        load_curve(&mut self.landmark_curve.borrow_mut(), h, PROP_CURVE_FF8);
        load_curve(&mut self.transient_aura_curve.borrow_mut(), h, PROP_CURVE_F100);
        self.base_desirability.set(prop_i32(h, PROP_F108).unwrap_or(80));
        self.set_desirability_threshold(prop_i32(h, PROP_DESIRABILITY_THRESHOLD).unwrap_or(80));
        if let Some(v) = prop_i32(h, PROP_F110) {
            self.set_decline_threshold(v);
        } else {
            self.set_decline_threshold(self.desirability_threshold());
        }
        // Cleared first: without the property the demand from population is off.
        let mut f114 = false;
        prop_bool(h, PROP_F114, &mut f114);
        self.set_demand_from_population_enabled(u8::from(f114));
        {
            let mut curves = self.stage_curves_mut();
            curves.clear();
            let mut n: u8 = 0;
            prop_u8(h, PROP_STAGE_CURVE_COUNT, &mut n);
            curves.resize_with(n as usize, ResponseCurve::new);
            for i in 0..n as usize {
                match h.get_property(PROP_STAGE_CURVE.wrapping_add(i.trunc::<u32>())) {
                    None => {
                        curves[i].set_response_curve_data(&[GridPoint { x: 0.0, y: 0.0 }]);
                    }
                    Some(p) => {
                        curves[i].set_response_curve_data_from_property(Some(&*p));
                    }
                }
            }
        }
        for (id, get, set) in [
            (
                PROP_POWER_SUPPLY_CAP,
                Self::power_supply_cap as fn(&Self) -> u8,
                Self::set_power_supply_cap as fn(&Self, u8),
            ),
            (PROP_WATER_SUPPLY_CAP, Self::water_supply_cap, Self::set_water_supply_cap),
            (PROP_FIRE_COVERAGE_CAP, Self::fire_coverage_cap, Self::set_fire_coverage_cap),
            (PROP_PARK_CAP, Self::park_cap, Self::set_park_cap),
        ] {
            let mut b = get(self);
            prop_u8(h, id, &mut b);
            set(self, b);
        }
        {
            let mut m = self.abandonment_thresholds_mut();
            for d in 1..=3u32 {
                m.insert(d, DEFAULT_ABANDONMENT_THRESHOLD);
            }
            if let Some(p) = h.get_property(PROP_ABANDONMENT_THRESHOLDS) {
                let f = p.get_property_value().float32_values();
                for d in 1..=3u32 {
                    // The count is not checked: a short array reads as 0.
                    m.insert(d, f.get(d as usize - 1).copied().unwrap_or_default());
                }
            }
        }
        let mut mono: u8 = 1;
        prop_u8(h, PROP_MONOPOLY_USE, &mut mono);
        self.set_monopoly_use(i32::from(mono));
        {
            let mut m = self.style_percentages_mut();
            m.clear();
            if let Some(p) = h.get_property(PROP_STYLE_PERCENTAGES) {
                let var = p.get_property_value();
                let src = var.uint32_values();
                let n = var.get_count();
                let mut i: u64 = 0;
                while u64::from(n) > i {
                    // The second element of the pair is not checked: with an odd count it reads as 0.
                    let k = src.get(i.wrap::<usize>()).copied().unwrap_or_default();
                    let pct = src.get(i.wrap::<usize>() + 1).copied().unwrap_or_default();
                    m.insert(k, Percentage(pct.to_f32_lossy() * 0.01));
                    i += 2;
                }
            }
        }
        prop_i32s(h, PROP_SUBJECTIVE_LOW, &mut self.subjective_low_mut());
        prop_i32s(h, PROP_SUBJECTIVE_HIGH, &mut self.subjective_high_mut())
    }

    fn grid_i16(g: &RefCell<Option<Rc<dyn SimGridInterface<i16>>>>, what: &str) -> Rc<dyn SimGridInterface<i16>> {
        g.borrow().clone().unwrap_or_else(|| panic!("{what} null (the original crashes)"))
    }

    /// Runs one step of the map update per call, driven by a state counter:
    /// 1: once Init is done, records the sim date number and moves to state 2.
    /// 2: sets every desirability cell to the (16-bit) desirability threshold value.
    /// 3 to 14, and 16: each present curve adds its source grid into the desirability grid, via a two-grid callback
    /// and `AddCurve`. The curves are: land value (curve 7 when the flag is set, otherwise curve 8), slope,
    /// residential proximity maps 1 to 3, commercial proximity maps (0x3320 and 0x3330), the park map,
    /// the four pollution grids, school and hospital grades, and crime.
    /// State 12 adds, per tract of the desirability grid, the curve applied to the smallest nonzero cell of the trip length map
    /// (255 if there are none).
    /// State 13 adds the commercial traffic map. State 14 adds the landmark map, then fills the special buildings list with the cursor at its start.
    /// State 16 adds the transient aura.
    /// 15: from the cursor, finds the first special building listing this subtype whose float data is present.
    /// It calls the radius-effect helper on the desirability grid at that building's tract, located from its position via a shift,
    /// with (float[3k] / tract size, float[3k+1], float[3k+2]). The cursor stops after it. When the list ends, moves to state 16.
    /// 17: sets desirability from the grid, and builds the growth list of tracts whose item byte 1 is nonzero.
    /// The population scan restarts, and finishes when its rectangle misses (0, 0). Moves to state 18.
    /// 18: timed population scan using a dynamic limit timer for `ms` with occupancy history.
    /// For each tract, population = round(capacity * clamp(desirability / 100, 0, 1)), as a 16-bit value,
    /// passed to the tract developer's `UpdatePopulation({this, x, z})`. Past the end, moves to state 19, then drops the timer.
    /// 19: if the threshold flag is set, weights the population below the threshold by (threshold - d) / 100 (at most 1)
    /// over the growth list. A change from the previous value goes to the source demand as the difference via `AddToDemandValue`.
    /// Moves to state 20.
    /// 20: sorts the growth list by desirability with `CompareDesirability`.
    /// The decline list is the items below the threshold, read from the last one backwards, and shuffled for purposes 5 to 8
    /// (using the random generator's `RandomUint32Uniform()` as the `CompareRandomize` seed mask).
    /// Items below the threshold are dropped. Each item's stage comes from the stage curves over the demand of its type:
    /// type 1 uses max(D(0x3001) + cities ratio * D(0x3301) / 2, D(0x1001)); type 2 uses D(0x3001) plus the same ratio term;
    /// type 3 uses D(0x4001). The result is multiplied by `GetStagePopulationMultiplier`. Moves to state 0.
    /// The idle timer started and destroyed in this step is never read, but starting it reads the clock ([`crate::land_value_simulator::idle_rz_timer_start`]).
    /// Unlike the original game, the profile byte passed to `UpdatePopulation` was previously an uninitialised stack byte and is 0 here.
    /// Unlike the original game, the special-building cursor is an index into the special buildings list.
    pub fn do_idle(&self, ms: u32) {
        crate::land_value_simulator::idle_rz_timer_start();
        let f1f0 = || Self::grid_i16(&self.working_desirability_map, "+0x1f0");
        match self.map_update_state() {
            1 => {
                if self.initialized() {
                    let sim = ctx().simulator();
                    self.set_update_start_date(sim.get_sim_date_number());
                    self.set_map_update_state(2);
                }
            }
            2 => {
                let g = f1f0();
                let data = g.get_grid_data();
                let cx = g.get_tract_count_x();
                let cz = g.get_tract_count_z();
                let v = (self.base_desirability.get().trunc::<u16>()).cast_signed();
                let d = &data;
                #[allow(
                    clippy::needless_range_loop,
                    reason = "the counts bound the fill, not the grid's own lengths; an oversized count must still panic"
                )]
                for x in 0..cx.max(0).wrap::<usize>() {
                    #[allow(
                        clippy::needless_range_loop,
                        reason = "the counts bound the fill, not the grid's own lengths; an oversized count must still panic"
                    )]
                    for z in 0..cz.max(0).wrap::<usize>() {
                        d[x][z].set(v);
                    }
                }
                self.set_map_update_state(3);
            }
            3 => {
                if let Some(c) = self.land_value_curve.borrow().as_deref() {
                    let lv = ctx().land_value_sim();
                    let src = if self.use_intrinsic_land_value.get() == 0 {
                        lv.get_total_land_value_map()
                    } else {
                        lv.get_intrinsic_land_value_map()
                    };
                    add_curve_grid(&*f1f0(), src, c, add_curve_u8);
                }
                self.set_map_update_state(4);
            }
            4 => {
                if let Some(c) = self.slope_curve.borrow().as_deref() {
                    let lv = ctx().land_value_sim();
                    add_curve_grid(&*f1f0(), lv.get_slope_map(), c, add_curve_f32);
                }
                self.set_map_update_state(5);
            }
            5 => {
                let rs = ctx().residential_sim();
                for (w, curve) in [
                    (1u32, &self.residential_proximity_curve_1),
                    (2, &self.residential_proximity_curve_2),
                    (3, &self.residential_proximity_curve_3),
                ] {
                    if let Some(c) = curve.borrow().as_deref() {
                        add_curve_grid(&*f1f0(), rs.get_proximity_map(BuildingOccupant_WealthType(w)), c, add_curve_u8);
                    }
                }
                self.set_map_update_state(6);
            }
            6 => {
                for (t, curve) in
                    [(0x3320u32, &self.commercial_proximity_curve_a), (0x3330, &self.commercial_proximity_curve_b)]
                {
                    if let Some(c) = curve.borrow().as_deref() {
                        add_curve_grid(&*f1f0(), commercial_proximity_map(t), c, add_curve_u8);
                    }
                }
                self.set_map_update_state(7);
            }
            7 => {
                if let Some(c) = self.park_curve.borrow().as_deref() {
                    let aura = ctx().aura_sim();
                    add_curve_grid(&*f1f0(), aura.get_park_map(), c, add_curve_i16);
                }
                self.set_map_update_state(8);
            }
            8 => {
                let ps = ctx().pollution_sim();
                for i in 0..=3u32 {
                    if let Some(c) = self.pollution_curves.borrow()[i as usize].as_deref() {
                        add_curve_grid(
                            &*f1f0(),
                            ps.get_pollution_grid(PollutionSimulator_PollutionType(i)),
                            c,
                            add_curve_i16,
                        );
                    }
                }
                self.set_map_update_state(9);
            }
            9 => {
                if let Some(c) = self.school_grade_curve.borrow().as_deref() {
                    let rs = ctx().residential_sim();
                    add_curve_grid(&*f1f0(), rs.get_school_average_grade_map(), c, add_curve_f32);
                }
                self.set_map_update_state(10);
            }
            10 => {
                if let Some(c) = self.hospital_grade_curve.borrow().as_deref() {
                    let rs = ctx().residential_sim();
                    add_curve_grid(&*f1f0(), rs.get_hospital_average_grade_map(), c, add_curve_f32);
                }
                self.set_map_update_state(11);
            }
            11 => {
                if let Some(c) = self.crime_curve.borrow().as_deref() {
                    let cs = ctx().crime_sim();
                    add_curve_grid(&*f1f0(), cs.get_crime_grid(), c, add_curve_u8);
                }
                self.set_map_update_state(12);
            }
            12 => {
                if let Some(c) = self.trip_length_curve.borrow().as_deref() {
                    self.add_trip_length_curve(c);
                }
                self.set_map_update_state(13);
            }
            13 => {
                if let Some(c) = self.commercial_traffic_curve.borrow().as_deref() {
                    let ts = ctx().traffic_sim();
                    add_curve_grid(&*f1f0(), ts.get_commercial_traffic_map(), c, add_curve_u8);
                }
                self.set_map_update_state(14);
            }
            14 => {
                if let Some(c) = self.landmark_curve.borrow().as_deref() {
                    let aura = ctx().aura_sim();
                    add_curve_grid(&*f1f0(), aura.get_landmark_map(), c, add_curve_i16);
                }
                self.set_map_update_state(15);
                let bds = self.building_development_sim.borrow().clone().expect("+0x30 null (the original crashes)");
                let special = bds.get_special_buildings();
                let mut l = self.special_buildings.borrow_mut();
                l.clear();
                l.extend(special);
                self.set_special_building_cursor(0);
            }
            15 => self.radius_effect_step(),
            16 => {
                if let Some(c) = self.transient_aura_curve.borrow().as_deref() {
                    let aura = ctx().aura_sim();
                    add_curve_grid(&*f1f0(), aura.get_transient_aura_grid(), c, add_curve_i8);
                }
                self.set_map_update_state(17);
            }
            17 => self.build_growth_list(),
            18 => self.set_occupancy(ms),
            19 => self.update_demand_from_population(),
            20 => self.plan_lists(),
            _ => {}
        }
    }

    /// For state 12: for each tract (x, z) of the desirability grid, takes the smallest nonzero `GetCellValue` (slot 7) of the traffic simulator's trip length map (slot 13) over the tract's cells (x * size + i, z * size + j). If there are none, the value is 255.
    /// That value goes through the curve, and the cell becomes `(int)(output + (float)cell)`.
    fn add_trip_length_curve(&self, c: &ResponseCurve) {
        let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
        let data = g.get_grid_data();
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let size = g.get_tract_size();
        let trip = ctx().traffic_sim().get_trip_length_map().expect("GetTripLengthMap null (the original crashes)");
        let (width, height) = (cx.max(0).wrap::<usize>(), cz.max(0).wrap::<usize>());
        // The smallest nonzero trip length of every tract, read in the original order from a snapshot of the map.
        let mut mins = Vec::with_capacity(width * height);
        for x in 0..cx.max(0) {
            let mut zcell: i32 = 0;
            for _ in 0..cz.max(0) {
                let mut m: i32 = 255;
                for i in 0..size.max(0) {
                    let px = i.wrapping_add(x.wrapping_mul(size));
                    for j in 0..size.max(0) {
                        let v = i32::from(trip.get_cell_value(px, zcell.wrapping_add(j)));
                        let lo = if m > v { v } else { m };
                        if v != 0 {
                            m = lo;
                        }
                    }
                }
                mins.push(m);
                zcell = zcell.wrapping_add(size);
            }
        }
        let mut cells: Vec<i16> =
            data.iter().take(width).flat_map(|row| row.iter().take(height).map(Cell::get)).collect();
        add_curve_to_tracts(c, &mins, &mut cells);
        for (row, chunk) in data.iter().zip(cells.chunks_exact(height.max(1))) {
            for (cell, v) in row.iter().zip(chunk) {
                cell.set(*v);
            }
        }
    }

    /// Handles `DoIdle` state 15, see [`Self::do_idle`].
    fn radius_effect_step(&self) {
        let len = self.special_buildings.borrow().len() as u64;
        let mut found = false;
        loop {
            let i = self.special_building_cursor();
            if i >= len {
                break;
            }
            let occ = self.special_buildings.borrow()[i.wrap::<usize>()].clone();
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            if let Some(p) = holder.get_property(PROP_SPECIAL_BUILDING_SUBTYPES) {
                let var = p.get_property_value();
                let ids = var.uint32_values();
                let n = var.get_count();
                let sub = self.sub_type().cast_unsigned();
                let mut k: u32 = 0;
                while n > k {
                    if ids.get(k as usize).copied().unwrap_or_default() == sub {
                        let holder2 = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                        if let Some(p2) = holder2.get_property(PROP_SPECIAL_BUILDING_EFFECTS) {
                            let var2 = p2.get_property_value();
                            let f = var2.float32_values();
                            let _ = var2.get_count();
                            let r = 2 + 3 * k as usize;
                            // The count is not checked: a short array reads as 0.
                            let a = f.get(r - 2).copied().unwrap_or_default();
                            let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
                            let size = g.get_tract_size();
                            let b = f.get(r - 1).copied().unwrap_or_default();
                            let c = f.get(r).copied().unwrap_or_default();
                            let mut pos = [0f32; 3];
                            occ.get_position(&mut pos);
                            let city = self.city.borrow().clone().expect("+0x20 null (the original crashes)");
                            let (mut cx, mut cz) = (0i32, 0i32);
                            city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                            let shift = g.get_tract_shift();
                            cx = cx.wrapping_shr(shift.cast_unsigned());
                            cz = cz.wrapping_shr(shift.cast_unsigned());
                            let data = g.get_grid_data();
                            let nx = g.get_tract_count_x();
                            let nz = g.get_tract_count_z();
                            add_radius_effect(&data, nx, nz, cx, cz, a / size.to_f32_lossy(), b, c);
                            found = true;
                        }
                        break;
                    }
                    k += 1;
                }
            }
            self.set_special_building_cursor(i + 1);
            if found {
                break;
            }
        }
        if self.special_building_cursor() >= len {
            self.set_map_update_state(16);
        }
    }

    /// Handles `DoIdle` state 17, see [`Self::do_idle`].
    fn build_growth_list(&self) {
        let f1e8 = self.zoned_cell_count_map.borrow().clone().expect("+0x1e8 null (the original crashes)");
        let dm = Self::grid_i16(&self.desirability_map, "desirabilityMap");
        let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
        let marks = f1e8.get_grid_data();
        let des = dm.get_grid_data();
        let src = g.get_grid_data();
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let mut list = self.growth_list_mut();
        list.clear();
        let marks = &marks;
        let des = &des;
        let src = &src;
        for x in 0..cx.max(0).wrap::<usize>() {
            for z in 0..cz.max(0).wrap::<usize>() {
                des[x][z].set(src[x][z].get());
                if marks[x][z].get() != 0 {
                    list.push(GrowthDeveloper_GrowthItem { x: x.trunc::<i32>(), z: z.trunc::<i32>(), flag: 1 });
                }
            }
        }
        drop(list);
        self.set_map_update_state(18);
        let mut it = self.scan_iterator_mut();
        let it = it.as_mut().expect("+0x180 null (the original crashes)");
        it.cur_x = 0;
        it.cur_z = 0;
        it.state = 0;
        if it.rect.x1 > 0 || it.rect.y1 > 0 || it.rect.x2 < 0 || it.rect.y2 < 0 {
            it.state = 2;
        }
    }

    /// Handles `DoIdle` state 18, see [`Self::do_idle`].
    fn set_occupancy(&self, ms: u32) {
        let history = &TIMER_HISTORY_SET_OCCUPANCY;
        let now = mach_absolute_time();
        let budget = (ms.cast_signed()).to_f32_lossy() * millisecs_to_cycles_coeff();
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
        let bds = self.building_development_sim.borrow().clone().expect("+0x30 null (the original crashes)");
        let tract = bds.get_tract_developer();
        let cap_g = self.capacity_map.borrow().clone().expect("capacityMap null (the original crashes)");
        let pop_g = Self::grid_i16(&self.population_map, "populationMap");
        let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
        let cap = cap_g.get_grid_data();
        let pop = pop_g.get_grid_data();
        let src = g.get_grid_data();
        let me = self.me.upgrade().map(|r| r as Rc<dyn GrowthDeveloperInterface>);
        loop {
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
            // The scan step is taken while the iterator is borrowed; the state change that ends the scan
            // happens after the borrow is released.
            let step = {
                let mut b = self.scan_iterator_mut();
                let it = b.as_mut().expect("+0x180 null (the original crashes)");
                match it.state.trunc::<u8>() {
                    0 => {
                        it.state = 1;
                        Some((it.cur_x, it.cur_z))
                    }
                    2 => None,
                    _ => {
                        it.cur_x = it.cur_x.wrapping_add(it.step);
                        let mut finished = false;
                        if it.cur_x > it.rect.x2 {
                            it.cur_x = it.rect.x1;
                            it.cur_z = it.step.wrapping_add(it.cur_z);
                            if it.cur_z > it.rect.y2 {
                                it.state = 2;
                                finished = true;
                            }
                        }
                        if finished { None } else { Some((it.cur_x, it.cur_z)) }
                    }
                }
            };
            let Some((x, z)) = step else {
                self.set_map_update_state(19);
                break;
            };
            let cap = &cap;
            let pop = &pop;
            let src = &src;
            let r = f32::from(src[x.wrap::<usize>()][z.wrap::<usize>()].get()) / 100.0;
            // maxss %xmm0 (r), %xmm1 (0); then minss %xmm1, %xmm0 (1.0).
            let r = if 0.0 > r { 0.0 } else { r };
            let r = if 1.0 < r { 1.0 } else { r };
            let v = f32::from(cap[x.wrap::<usize>()][z.wrap::<usize>()].get()) * r + 12_582_912.0;
            pop[x.wrap::<usize>()][z.wrap::<usize>()].set((v.to_bits().trunc::<u16>()).cast_signed());
            let profile = BuildingDevelopmentSimulator_GrowthProfile {
                developer: me.clone(),
                value_8: x,
                density_type: z,
                min_level: 0,
            };
            tract.as_ref().expect("GetTractDeveloper null (the original crashes)").update_population(&profile);
        }
        dynamic_limit_timer_drop(&mut timer);
    }

    /// Handles `DoIdle` state 19, see [`Self::do_idle`].
    fn update_demand_from_population(&self) {
        let mut total: i32 = 0;
        let mut _v135: f32 = 0.0;
        if self.demand_from_population_enabled() != 0 {
            let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
            let p = Self::grid_i16(&self.population_map, "populationMap");
            let d = g.get_grid_data();
            let pd = p.get_grid_data();
            let list = self.growth_list_ref();
            if !list.is_empty() {
                let thr = self.desirability_threshold();
                let d = &d;
                let pd = &pd;
                for it in list.iter() {
                    let dv = i32::from(d[it.x.wrap::<usize>()][it.z.wrap::<usize>()].get());
                    if thr > dv {
                        let f = thr.wrapping_sub(dv).to_f32_lossy() / 100.0;
                        let f = if 1.0 < f { 1.0 } else { f };
                        total = total.wrapping_add(cvtt_i32(
                            f32::from(pd[it.x.wrap::<usize>()][it.z.wrap::<usize>()].get()) * f,
                        ));
                    }
                }
                _v135 = 1.0;
            }
        }
        if total != self.last_population_demand() {
            let diff = total.wrapping_sub(self.last_population_demand());
            self.source_demand
                .borrow()
                .clone()
                .expect("sourceDemand null (the original crashes)")
                .add_to_demand_value(diff.to_f32_lossy());
            self.set_last_population_demand(total);
        }
        self.set_map_update_state(20);
    }

    /// Handles `DoIdle` state 20, see [`Self::do_idle`].
    fn plan_lists(&self) {
        let g = Self::grid_i16(&self.working_desirability_map, "+0x1f0");
        let data = g.get_grid_data();
        {
            // The desirability data comes from `working_desirability_map`; the growth list is
            // sorted with `CompareDesirability`.
            let map = &data;
            framework::libcxx::sort(&mut self.growth_list_mut(), |a, b| compare_desirability(map, a, b));
        }
        {
            let list = self.growth_list_ref().clone();
            let threshold = self.decline_threshold();
            let mut decl = self.decline_list_mut();
            decl.clear();
            for it in list.iter().rev() {
                let v = g.get_tract_value(it.x, it.z);
                if threshold > i32::from(v) {
                    decl.push(*it);
                }
            }
        }
        if (self.purpose().cast_unsigned()).wrapping_sub(5) < 4 {
            let seed_mask = with_s_random(framework::random::Random::random_uint32_uniform_raw);
            framework::libcxx::sort(&mut self.decline_list_mut(), |a, b| compare_randomize(seed_mask, a, b));
        }
        {
            let thr = self.desirability_threshold();
            let mut list = self.growth_list_mut();
            let mut i = 0;
            while i < list.len() {
                let v = g.get_tract_value(list[i].x, list[i].z);
                if thr > i32::from(v) {
                    list.remove(i);
                } else {
                    i += 1;
                }
            }
        }
        let ds = ctx().demand_sim();
        let supply =
            |id: u32, f: u32| ds.get_demand(id, f).expect("GetDemand null (the original crashes)").query_supply_value();
        let demand: f32 = match self.type_() {
            1 | 2 => {
                let ns = ctx().neighbors_sim();
                let mut a: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
                ns.get_connected_cities(&mut a, false);
                let n1 = a.len().trunc::<i32>();
                let mut b: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
                ns.get_all_connected_cities(&mut b, false);
                let n2 = b.len().trunc::<i32>();
                let base = supply(0x3001, 0);
                let extra = if n2 > 0 {
                    let d = supply(0x3301, 0x1_0000);
                    n1.to_f32_lossy() / n2.to_f32_lossy() * d * 0.5
                } else {
                    0.0
                };
                if self.type_() == 1 {
                    let v = base + extra;
                    let r = supply(0x1001, 0);
                    // maxss %xmm0 (residential), %xmm1 (sum): NaN takes the residential value.
                    if v > r { v } else { r }
                } else {
                    base + extra
                }
            }
            3 => supply(0x4001, 0x2_0000),
            _ => 0.0,
        };
        let bds = self.building_development_sim.borrow().clone().expect("+0x30 null (the original crashes)");
        let mult = bds.get_stage_population_multiplier();
        let n = self.growth_list_ref().len().to_f32_lossy();
        let curves = self.stage_curves_ref().clone();
        let mut stages = curves.len().wrap::<i64>();
        if stages.trunc::<i32>() > 0 {
            let x = demand * mult;
            let mut cum = curve_output(&curves[stages.wrap::<usize>() - 1], x);
            let mut list = self.growth_list_mut();
            for (i, it) in list.iter_mut().enumerate() {
                if stages.trunc::<i32>() >= 2 {
                    let pct = (i.trunc::<i32>()).wrapping_mul(100).to_f32_lossy() / n;
                    // ucomiss + jb: NaN skips.
                    if pct >= cum {
                        let mut k = stages;
                        loop {
                            let out = curve_output(&curves[(k - 2).wrap::<usize>()], x);
                            stages = k - 1;
                            cum += out;
                            if k < 3 {
                                break;
                            }
                            if !(pct >= cum) {
                                break;
                            }
                            k = stages;
                        }
                    }
                }
                it.flag = stages.trunc::<i32>();
            }
        }
        self.set_map_update_state(0);
    }

    /// Updates the max capacity map over a cell rect. The rect is shifted down by the max-capacity map's tract shift, with the ends clamped to count - 1 and to at least the start. This gives the tracts, iterated z outer and x inner.
    /// For each tract, its cells (z outer, x inner) are checked. A cell counts when its sign-extended zone byte (from `GetZoneType`) fits the zone in the construction info, checked with `BuildingFitsInZone`. The max capacity of each counted cell, from `GetMaxCapacity(zone, purpose, wealth)`, is summed as a float, in that order.
    /// The tract's count field gets the number of counted cells (byte). The max capacity map stores the low 16 bits of `sum + 12582912.0f`, which rounds to nearest even.
    /// Returns nothing.
    pub fn update_max_capacity(&self, rect: &GridRect<i32>) {
        if giant_replay_defer_growth_capacity() {
            let prev = self.deferred_capacity_rect.get();
            let next = match prev {
                Some(r) => GridRect {
                    x1: r.x1.min(rect.x1),
                    y1: r.y1.min(rect.y1),
                    x2: r.x2.max(rect.x2),
                    y2: r.y2.max(rect.y2),
                },
                None => {
                    PORT_GIANT_REPLAY_DEFERRED_GROWTH.with(|v| v.borrow_mut().push(self.me.clone()));
                    *rect
                }
            };
            self.deferred_capacity_rect.set(Some(next));
            return;
        }
        let mc = self.max_capacity_map.borrow().clone().expect("maxCapacityMap null (the original crashes)");
        let s = mc.get_tract_shift().cast_unsigned();
        let tx1 = rect.x1.wrapping_shr(s);
        let tz1 = rect.y1.wrapping_shr(s);
        let mut tx2 = rect.x2.wrapping_shr(s);
        let mut tz2 = rect.y2.wrapping_shr(s);
        if tx2 >= mc.get_tract_count_x() {
            tx2 = mc.get_tract_count_x().wrapping_sub(1);
        }
        if tz2 >= mc.get_tract_count_z() {
            tz2 = mc.get_tract_count_z().wrapping_sub(1);
        }
        let mut p = BuildingDevelopmentSimulator_ConstructionProfile::default();
        GrowthDeveloperInterface::get_construction_info(self, &mut p);
        let ex = if tx2 < tx1 { tx1 } else { tx2 };
        let ez = if tz2 < tz1 { tz1 } else { tz2 };
        let zm = self.zone_manager.borrow().clone().expect("+0x50 null (the original crashes)");
        let bds = self.building_development_sim.borrow().clone().expect("+0x30 null (the original crashes)");
        let f1e8 = self.zoned_cell_count_map.borrow().clone().expect("+0x1e8 null (the original crashes)");
        let mut tz = tz1;
        loop {
            let mut tx = tx1;
            loop {
                let cx1 = tx.wrapping_shl(s);
                let cz1 = tz.wrapping_shl(s);
                let mut cx2 = tx.wrapping_add(1).wrapping_shl(s).wrapping_sub(1);
                let mut cz2 = tz.wrapping_add(1).wrapping_shl(s).wrapping_sub(1);
                if cx2 < cx1 {
                    cx2 = cx1;
                }
                if cz2 < cz1 {
                    cz2 = cz1;
                }
                let mut count: u32 = 0;
                let mut sum: f32 = 0.0;
                let mut cz = cz1;
                loop {
                    let mut cx = cx1;
                    loop {
                        let zone = i32::from(zm.get_zone_type(cx, cz).trunc::<i8>());
                        if crate::building_development_simulator::BuildingDevelopmentSimulator::building_fits_in_zone_static(p.zone_category, zone.cast_unsigned()) {
                            count = count.wrapping_add(1);
                            let cap = bds.get_max_capacity(
                                ZoneManager_ZoneType(zone.cast_unsigned()),
                                BuildingOccupant_PurposeType(self.purpose().cast_unsigned()),
                                BuildingOccupant_WealthType(self.wealth().cast_unsigned()),
                            );
                            sum += cap;
                        }
                        if cx >= cx2 {
                            break;
                        }
                        cx += 1;
                    }
                    if cz >= cz2 {
                        break;
                    }
                    cz += 1;
                }
                f1e8.set_tract_value(tx, tz, count.trunc::<u8>());
                mc.set_tract_value(tx, tz, (sum + 12_582_912.0f32).to_bits().trunc::<u16>());
                if tx >= ex {
                    break;
                }
                tx += 1;
            }
            if tz >= ez {
                break;
            }
            tz += 1;
        }
    }
}

#[cfg(test)]
mod tests_basics;
#[cfg(test)]
mod tests_capacity;
#[cfg(test)]
mod tests_desirability;
#[cfg(test)]
mod tests_idle;
#[cfg(test)]
mod tests_messages;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_static_seed;
#[cfg(test)]
mod tests_support;
#[cfg(test)]
mod tests_tunables;

#[cfg(test)]
mod tests_plain_state;
