//! Growth developer for one tract. It covers the constructor, COM interface, tunables, serialization, styles, decline, population updates, and the helpers for candidate lots, growth records and build attempts.
//! Init, Shutdown, Grow and the candidate search, scoring and building are still `todo!`.
//! Fields: the city services Init copies in, the tunables, the tunable styles, years between style changes, values Grow copies from the growth profile, active styles, the current style index, years since the last style change, and a one-style-at-a-time flag.

#![allow(clippy::too_many_arguments)]

use av_iface::msg::{self, MessageId};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use avenue_mod_api::{
    Candidate, CellRect, Flow, GrowthCandidateEvent, Hook, LotConfigId, LotEvent, ObjRef, Tgi, ZoneKind,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};
use std::thread::LocalKey;

use ::av_lib::load_save_help::{LoadError, RandomIterator, read_bounded_count, read_i32_checked, read_u32_checked};
use av_iface::*;
use framework::libcxx::{ByAddress, ByCreation};
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use framework::random::Random;

type DeveloperType = BuildingDevelopmentSimulator_DeveloperType;
type GrowthProfile = BuildingDevelopmentSimulator_GrowthProfile;
type Outcome = TractDeveloper_Outcome;

/// Class ID of the tract developer component.
pub const CLSID_TRACT_DEVELOPER: u32 = 0x2990_c142;
/// Interface ID of the second message-target interface, the sub-object returned by the interface lookup.
pub const IID_TRACT_DEVELOPER_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Message counted once per year by the message handler.
pub const MSG_TRACT_DEVELOPER_YEAR: u32 = <msg::StartCoalesce as MessageId>::ID;
/// The tunables exemplar is identified by its type, group and instance.
const TUNABLES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xe8da_7677 };
/// IID of cISCResExemplar passed to `GetResource` (0xa52160f5).
const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// A `CandidateLot`* of the original: the vectors of candidates share them (the
/// `BuildAttemptRecord` copy is shallow), so they are reference counted here.
pub type CandidateLotRef = Rc<RefCell<CandidateLot>>;

/// The key of a lot in the developer's lot sets. The game orders those sets by lot pointer, and
/// in its reference runs a lot created later always sits at a higher address, so the sets walk
/// their lots in creation order: older lots first.
pub fn lot_key(lot: Rc<dyn LotInterface>) -> ByCreation<Rc<dyn LotInterface>> {
    let serial = lot.creation_serial();
    ByCreation(lot, serial)
}

/// The key of a lot configuration in the developer's configuration sets: creation order, for the
/// same reason as [`lot_key`]. The game creates the standard configurations in ascending ID order,
/// so the building pick (the n-th compatible configuration) counts them in that order.
pub fn configuration_key(cfg: Rc<dyn LotConfigurationInterface>) -> ByCreation<Rc<dyn LotConfigurationInterface>> {
    let serial = cfg.creation_serial();
    ByCreation(cfg, serial)
}

/// Largest active-style count a save may announce.
const MAX_SAVED_STYLES: u32 = 1 << 16;

/// A candidate lot considered for building.
/// Its vectors and set are released automatically when it is dropped.
pub struct CandidateLot {
    /// Which variant applies: 1, 2 and 4 use the one lot in `lot`; 3 uses the set in `lots`.
    pub kind: i32,
    /// A pointer to the lot.
    pub lot: Option<Rc<dyn LotInterface>>,
    /// Lot x and z location, read from the lot.
    pub x: i32,
    pub z: i32,
    /// Direction the lot faces; -1 until `GetBoundingRect` reads it from the lot.
    pub facing: i32,
    /// Lot size, read from the lot.
    pub size_x: u8,
    pub size_z: u8,
    /// A set of lot pointers, in creation order (see [`lot_key`]).
    pub lots: BTreeSet<ByCreation<Rc<dyn LotInterface>>>,
    /// Existing capacity, and the count of lots in state 4. -1 means not computed.
    pub capacity: i32,
    pub state4_capacity: i32,
    /// The largest growth stage of the existing lots.
    pub max_growth_stage: i32,
    /// The largest building profile wealth among the existing buildings.
    pub max_building_wealth: i32,
    /// Bit `w` set: an occupied (not abandoned, state other than 4) existing building has profile wealth `w`.
    /// Read only by the No Kick Out option.
    pub occupied_wealth_mask: u32,
    /// Set to -1.0 in the constructor.
    pub score: f32,
    /// Bounding rectangle: x1, y1, x2, y2. -1 means not computed.
    pub rect: GridRect<i32>,
    /// 36 bytes the constructor leaves alone; the candidate search writes them.
    pub bytes_5c: [u32; 9],
    pub subdivision_count: u8,
    /// A list of 4 integers, one entry per side.
    pub street_counts: Vec<i32>,
    pub road_counts: Vec<i32>,
    pub avenue_counts: Vec<i32>,
    pub rail_counts: Vec<i32>,
    pub road_required: u8,
}

impl CandidateLot {
    /// Starts with kind 0 and no lot. Location, facing, capacities and bounding rect are -1, size is 0, and score is -1.0.
    /// The four vectors start with four zeros each.
    /// Fields that `FindExistingCapacity` clears before reading are not set here. Every field is initialized to 0.
    pub fn new() -> Self {
        CandidateLot {
            kind: 0,
            lot: None,
            x: -1,
            z: -1,
            facing: -1,
            size_x: 0,
            size_z: 0,
            lots: BTreeSet::new(),
            capacity: -1,
            state4_capacity: -1,
            max_growth_stage: 0,
            max_building_wealth: 0,
            occupied_wealth_mask: 0,
            score: f32::from_bits(0xbf80_0000),
            rect: GridRect { x1: -1, y1: -1, x2: -1, y2: -1 },
            bytes_5c: [0; 9],
            subdivision_count: 0,
            street_counts: vec![0; 4],
            road_counts: vec![0; 4],
            avenue_counts: vec![0; 4],
            rail_counts: vec![0; 4],
            road_required: 0,
        }
    }
}

impl Default for CandidateLot {
    fn default() -> Self {
        Self::new()
    }
}

/// Record of one build attempt, holding its candidate lots.
#[derive(Default)]
pub struct BuildAttemptRecord {
    pub is_retry: u8,
    /// A set of lot configuration pointers, in creation order (see [`configuration_key`]).
    pub configurations: BTreeSet<ByCreation<Rc<dyn LotConfigurationInterface>>>,
    /// A list of pointers to `CandidateLot`.
    pub candidates: Vec<CandidateLotRef>,
    /// 28 bytes that the copy constructor copies; recording a build attempt fills them.
    pub state_words_38: [u32; 7],
}

impl Clone for BuildAttemptRecord {
    /// Clones the record. The set is rebuilt element by element, the candidate reference vector is copied shallowly (the same candidate lots are shared), and the trailing plain values are copied.
    fn clone(&self) -> Self {
        BuildAttemptRecord {
            is_retry: self.is_retry,
            configurations: self.configurations.iter().map(|c| ByCreation(c.0.clone(), c.1)).collect(),
            candidates: self.candidates.clone(),
            state_words_38: self.state_words_38,
        }
    }
}

/// One half of a growth record: the last successful attempt, or the last failed one.
#[derive(Clone, Default)]
pub struct GrowthAttempt {
    pub word_0: u64,
    /// The day of the attempt (the last successful build keeps the largest, the last failed build
    /// wants it non-zero).
    pub day: u32,
    /// What the growth attempt recording writes.
    pub attempt_words_0c: [u32; 13],
    /// A list of `BuildAttemptRecord`.
    pub build_attempts: Vec<BuildAttemptRecord>,
    /// A list of lists of unsigned integers.
    pub outcome_counters: Vec<Vec<u32>>,
}

/// Growth record kept per tract in the tract map. Its fields are released when it is dropped.
#[derive(Clone, Default)]
pub struct GrowthRecord {
    pub success: GrowthAttempt,
    pub failed: GrowthAttempt,
}

thread_local! {
    /// Pool of candidate lots ready for reuse.
    static POOL: RefCell<Vec<CandidateLotRef>> = const { RefCell::new(Vec::new()) };
    /// Static iterator state for ListExistingLots.
    static LIST_EXISTING_LOTS_IT: RefCell<RandomIterator> = RefCell::new(new_static_iterator());
    /// Static iterator state for Decline.
    static DECLINE_IT: RefCell<RandomIterator> = RefCell::new(new_static_iterator());
}

/// The guard's init of both static iterators: the first two bytes are 1 (u16 257), the third is 1,
/// `current` is 0, `f38` is 1, and the rest are 0. The iterator's drop is registered to run at
/// exit.
fn new_static_iterator() -> RandomIterator {
    RandomIterator { valid: 1, flags: 1, state: 1, current: 0, step: 1, ..Default::default() }
}

/// Steps the random iterator. Mode 0 walks the list of packed x/z cells (x << 8 | z). Mode 1 walks the cells with a prime step: cur = (cur + step) % N. The cell is x = left + cur % width and z = top + cur / width.
/// Reaching the last cell sets the state to 2. Going past the end also sets the state to 2 and returns None.
fn next_cell(it: &mut RandomIterator) -> Option<(i32, i32)> {
    if it.flags == 0 {
        let n = (it.cells.len() as u64).trunc::<i32>();
        let i = it.counter_30;
        if i >= n {
            it.valid = 2;
            return None;
        }
        it.counter_30 = i.wrapping_add(1);
        let w = it.cells[i.wrap::<usize>()];
        if i.wrapping_add(1) == n {
            it.valid = 2;
        }
        Some((i32::from(w >> 8), i32::from(w & 0xff)))
    } else {
        let i = it.counter_30;
        it.counter_30 = i.wrapping_add(1);
        let n = it.modulus;
        if i >= n {
            it.valid = 2;
            return None;
        }
        let cur = it.step.wrapping_add(it.current).wrapping_rem(n);
        it.current = cur;
        let w = it.rect.right.wrapping_add(1i32.wrapping_sub(it.rect.left));
        let x = it.rect.left.wrapping_add(cur.wrapping_rem(w));
        let z = cur.wrapping_div(w).wrapping_add(it.rect.top);
        if i.wrapping_add(1) == n {
            it.valid = 2;
        }
        Some((x, z))
    }
}

/// The tract walk of ListExistingLots/Decline: the static iterator gets the tract's cell rect
/// (`x << shift` .. `((x + 1) << shift) - 1`, at least one cell), `+2 = 1`, Reset(true), and each
/// cell goes to `visit` until the iterator reaches state 2.
fn walk_tract(
    key: &'static LocalKey<RefCell<RandomIterator>>,
    x: i32,
    z: i32,
    shift: i32,
    mut visit: impl FnMut(i32, i32),
) {
    let s = shift.cast_unsigned();
    key.with(|c| {
        let mut it = c.borrow_mut();
        let left = x.wrapping_shl(s);
        let top = z.wrapping_shl(s);
        let r1 = x.wrapping_add(1).wrapping_shl(s);
        let b1 = z.wrapping_add(1).wrapping_shl(s);
        it.rect.left = left;
        it.rect.top = top;
        it.rect.right = r1.wrapping_sub(1);
        it.rect.bottom = b1.wrapping_sub(1);
        if r1 <= left {
            it.rect.right = left;
        }
        if b1 <= top {
            it.rect.bottom = top;
        }
        it.state = 1;
        it.reset(true);
    });
    if key.with(|c| c.borrow().valid) == 2 {
        return;
    }
    loop {
        let Some((cx, cz)) = key.with(|c| next_cell(&mut c.borrow_mut())) else { return };
        visit(cx, cz);
        if key.with(|c| c.borrow().valid) == 2 {
            return;
        }
    }
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_i32;

/// The inline property lookup, the property value getter, and the float read used when reading
/// simulator tunable values: the first two floats, read without a count check (as the original).
fn prop_f32_pair(h: &dyn PropertyHolderInterface, id: u32) -> Option<(f32, f32)> {
    let p = h.get_property(id)?;
    let v = p.get_property_value_mut();
    let f = v.float32_values();
    // A short array reads as 0.
    let first = f.first().copied().unwrap_or_default();
    let second = f.get(1).copied().unwrap_or_default();
    Some((first, second))
}

/// Growth records per developer type, keyed by tract coordinates.
type GrowthRecordMap = BTreeMap<DeveloperType, BTreeMap<(i32, i32), GrowthRecord>>;

/// Plain-data core of [`TractDeveloper`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct TractDeveloperState {
    /// Whether initialization is done.
    pub initialized: u8,
    /// Tunable 0x47e2c500, 1.5.
    pub growth_factor_78: f32,
    /// Tunable pair 0x47e2c501: 0.0, 1.2.
    pub takeover_limit_factor: f32,
    pub takeover_reoccupy_factor: f32,
    /// Tunable 0x47e2c502, 1.5.
    pub tunable_84: f32,
    /// The random spread used when updating population (tunable 0x47e2c530, 0.2).
    pub population_random_spread: f32,
    /// The range used when updating population once the factor reaches 1 (tunable pair 0x47e2c531).
    pub population_range_min: f32,
    pub population_range_max: f32,
    /// Tunable flag, true by default.
    pub allow_higher_wealth: bool,
    /// The tunable styles.
    pub tunable_styles: Vec<u32>,
    /// The tunable gap in years between style changes, 40 when the tunable is 0.
    pub years_between_style_changes: i32,
    /// The tract of the growth profile.
    pub tract_x: i32,
    pub tract_z: i32,
    /// Stage copied from the growth profile's byte field, zero-extended when Grow copies it.
    pub profile_stage: i32,
    /// Written by Grow.
    pub tract_capacity: i32,
    pub demand_target: i32,
    pub demand_limit: i32,
    pub built_capacity: i32,
    pub subdivision_capacity: i32,
    pub is_retry_lap: u8,
    pub last_land_value: i32,
    pub min_building_capacity: i32,
    pub max_building_capacity: i32,
    pub outcome_list_addr: u64,
    pub non_abandoned_flag: u8,
    /// The styles currently in use.
    pub active_styles: Vec<u32>,
    /// Count of years since the last style change.
    pub years_since_style_change: u32,
    /// A date, holding the day number.
    pub sim_day: u32,
    pub recorded_tract: [i32; 2],
    pub recorded_stats: [i32; 7],
    /// A list of lists of unsigned integers: outcome counters (`IsLotConfigurationSuitable`
    /// counts in [7]).
    pub outcome_counters: Vec<Vec<u32>>,
}

impl TractDeveloperState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: 0,
            growth_factor_78: f32::from_bits(0x3fc0_0000),
            takeover_limit_factor: 0.0,
            takeover_reoccupy_factor: f32::from_bits(0x3f99_999a),
            tunable_84: f32::from_bits(0x3fc0_0000),
            population_random_spread: f32::from_bits(0x3e4c_cccd),
            population_range_min: f32::from_bits(0x3dcc_cccd),
            population_range_max: f32::from_bits(0x3dcc_cccd),
            allow_higher_wealth: true,
            tunable_styles: Vec::new(),
            years_between_style_changes: 0,
            tract_x: 0,
            tract_z: 0,
            profile_stage: 0,
            tract_capacity: 0,
            demand_target: 0,
            demand_limit: 0,
            built_capacity: 0,
            subdivision_capacity: 0,
            is_retry_lap: 0,
            last_land_value: 0,
            min_building_capacity: 0,
            max_building_capacity: 0,
            outcome_list_addr: 0,
            non_abandoned_flag: 0,
            active_styles: Vec::new(),
            years_since_style_change: 0,
            sim_day: 0,
            recorded_tract: [0; 2],
            recorded_stats: [0; 7],
            outcome_counters: Vec::new(),
        }
    }
}

/// TractDeveloper.
pub struct TractDeveloper {
    /// Self handle: `shutdown_impl`, `init_r8` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<TractDeveloper>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The message server (MS2), held as a smart pointer.
    pub ms2: RefCell<Option<Rc<dyn framework::message2::MessageServer2Interface>>>,
    /// The city, held as a smart pointer.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The building development simulator, held as a smart pointer.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// The land value simulator, held as a smart pointer.
    pub land_value_sim: RefCell<Option<Rc<dyn LandValueSimulatorInterface>>>,
    /// The lot configuration manager, held as a smart pointer.
    pub lot_configuration_manager: RefCell<Option<Rc<dyn LotConfigurationManagerInterface>>>,
    /// The lot developer, held as a smart pointer.
    pub lot_developer: RefCell<Option<Rc<dyn LotDeveloperInterface>>>,
    /// The lot manager, held as a smart pointer.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The plumbing simulator, held as a smart pointer.
    pub plumbing_sim: RefCell<Option<Rc<dyn PlumbingSimulatorInterface>>>,
    /// The power simulator, held as a smart pointer.
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    /// The traffic simulator, held as a smart pointer.
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    /// The zone manager, held as a smart pointer.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// Tunable pair 0x47e2c510: 1.0, 0.2, read when scoring candidate lots.
    pub capacity_score_weight: Cell<f32>,
    pub state4_capacity_score_weight: Cell<f32>,
    /// Tunable pair 0x47e2c511: 10.0, 5.0, read when scoring candidate lots.
    pub aggregation_score_weight: Cell<f32>,
    pub subdivision_score_bonus: Cell<f32>,
    /// The developer of the growth profile, copied by Grow.
    pub growth_developer: RefCell<Option<Rc<dyn GrowthDeveloperInterface>>>,
    /// Filled in by the developer during Grow.
    pub construction_info: Cell<[i32; 4]>,
    /// A set of the lots already in the tract (`ListExistingLots`), in creation order (see
    /// [`lot_key`]).
    pub existing_lots: RefCell<BTreeSet<ByCreation<Rc<dyn LotInterface>>>>,
    /// A set of the lot configurations, in creation order (see [`configuration_key`]).
    pub configurations: RefCell<BTreeSet<ByCreation<Rc<dyn LotConfigurationInterface>>>>,
    /// A list of candidate lots (`CandidateLot`).
    pub candidates: RefCell<Vec<CandidateLotRef>>,
    /// The lot configuration picked (`PickBuilding`).
    pub picked_configuration: RefCell<Option<Rc<dyn LotConfigurationInterface>>>,
    pub picked_building_type: Cell<i32>,
    /// Map from each lot (by address) to its outcome.
    pub lot_outcomes: RefCell<BTreeMap<ByAddress<Rc<dyn LotInterface>>, Outcome>>,
    /// Index of the current style in `active_styles`.
    pub current_style_index: Cell<u32>,
    /// 1 = one style at a time (`UseAllStylesAtOnce` stores the negation).
    pub one_style_at_a_time: Cell<u8>,
    /// A map from (wealth, purpose) keys to lot configuration filters: the lot sizes filter
    /// (`LotSizesFilter`) that `ListPossibleLotConfigurations` creates and registers.
    pub filters: RefCell<BTreeMap<(i32, i32), Rc<dyn LotConfigurationFilterInterface>>>,
    /// The attempt Grow is recording (`RecordGrowthAttempt`).
    pub recorded_developer: RefCell<Option<Rc<dyn GrowthDeveloperInterface>>>,
    /// A list of build attempt records (`BuildAttemptRecord`).
    pub build_attempts: RefCell<Vec<BuildAttemptRecord>>,
    /// A map from developer type to a map from (int, int) pairs to growth records.
    pub growth_records: RefCell<GrowthRecordMap>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<TractDeveloperState>,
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

impl TractDeveloper {
    state_accessors! {
        initialized, set_initialized: u8;
        growth_factor_78, set_growth_factor_78: f32;
        takeover_limit_factor, set_takeover_limit_factor: f32;
        takeover_reoccupy_factor, set_takeover_reoccupy_factor: f32;
        tunable_84, set_tunable_84: f32;
        population_random_spread, set_population_random_spread: f32;
        population_range_min, set_population_range_min: f32;
        population_range_max, set_population_range_max: f32;
        allow_higher_wealth, set_allow_higher_wealth: bool;
        years_between_style_changes, set_years_between_style_changes: i32;
        tract_x, set_tract_x: i32;
        tract_z, set_tract_z: i32;
        profile_stage, set_profile_stage: i32;
        tract_capacity, set_tract_capacity: i32;
        demand_target, set_demand_target: i32;
        demand_limit, set_demand_limit: i32;
        built_capacity, set_built_capacity: i32;
        subdivision_capacity, set_subdivision_capacity: i32;
        is_retry_lap, set_is_retry_lap: u8;
        last_land_value, set_last_land_value: i32;
        min_building_capacity, set_min_building_capacity: i32;
        max_building_capacity, set_max_building_capacity: i32;
        outcome_list_addr, set_outcome_list_addr: u64;
        non_abandoned_flag, set_non_abandoned_flag: u8;
        years_since_style_change, set_years_since_style_change: u32;
        sim_day, set_sim_day: u32;
        recorded_tract, set_recorded_tract: [i32; 2];
        recorded_stats, set_recorded_stats: [i32; 7];
    }
    state_ref_accessors! {
        tunable_styles, tunable_styles_ref, tunable_styles_mut: Vec<u32>;
        active_styles, active_styles_ref, active_styles_mut: Vec<u32>;
        outcome_counters, outcome_counters_ref, outcome_counters_mut: Vec<Vec<u32>>;
    }
}

framework::concrete_slot!(TractDeveloper);

impl TractDeveloper {
    /// Creates the developer with no services set and tunables at their defaults (1.5, 0.0, 1.2, 1.5, 1.0, 0.2, 10.0, 5.0, 0.2, 0.1, 0.1, true).
    /// Containers are empty, the style index is 0, one-style-at-a-time is enabled, and the years count is 0.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| TractDeveloper {
                me: me.clone(),
                ref_count: framework::refcount::RefCount::new(0),
                ms2: RefCell::new(None),
                city: RefCell::new(None),
                building_development_sim: RefCell::new(None),
                land_value_sim: RefCell::new(None),
                lot_configuration_manager: RefCell::new(None),
                lot_developer: RefCell::new(None),
                lot_manager: RefCell::new(None),
                plumbing_sim: RefCell::new(None),
                power_sim: RefCell::new(None),
                traffic_sim: RefCell::new(None),
                zone_manager: RefCell::new(None),
                capacity_score_weight: Cell::new(1.0),
                state4_capacity_score_weight: Cell::new(f32::from_bits(0x3e4c_cccd)),
                aggregation_score_weight: Cell::new(10.0),
                subdivision_score_bonus: Cell::new(5.0),
                growth_developer: RefCell::new(None),
                construction_info: Cell::new([0; 4]),
                existing_lots: RefCell::new(BTreeSet::new()),
                configurations: RefCell::new(BTreeSet::new()),
                candidates: RefCell::new(Vec::new()),
                picked_configuration: RefCell::new(None),
                picked_building_type: Cell::new(0),
                lot_outcomes: RefCell::new(BTreeMap::new()),
                current_style_index: Cell::new(0),
                one_style_at_a_time: Cell::new(1),
                filters: RefCell::new(BTreeMap::new()),
                recorded_developer: RefCell::new(None),
                build_attempts: RefCell::new(Vec::new()),
                growth_records: RefCell::new(BTreeMap::new()),
                st: RefCell::new(TractDeveloperState::new()),
            });
            TractDeveloper::publish_concrete(&rc);
            rc
        }
    }

    fn developer(&self) -> Rc<dyn GrowthDeveloperInterface> {
        self.growth_developer.borrow().clone().expect("+0xc8 developer null (the original does not test)")
    }

    fn bds(&self) -> Rc<dyn BuildingDevelopmentSimulatorInterface> {
        self.building_development_sim.borrow().clone().expect("+0x30 null (the original does not test)")
    }

    fn lots(&self) -> Rc<dyn LotManager> {
        self.lot_manager.borrow().clone().expect("+0x50 null (the original does not test)")
    }

    /// Reads each tunable: it gets its default, then the exemplar's value. The tunable styles become the active ones when none are set (index 0). An index past the end resets to 0. Years are read only when they are 0, defaulting to 40.
    /// Returns early if the exemplar is missing.
    pub fn read_simulator_tunable_values(&self) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&TUNABLES_KEY, IID_ISC_RES_EXEMPLAR) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar without property holder");
        let h: &dyn PropertyHolderInterface = &*h;

        let mut f = f32::from_bits(0x3fc0_0000);
        self.set_growth_factor_78(f);
        prop_f32(h, 0x47e2_c500, &mut f);
        self.set_growth_factor_78(f);
        self.set_takeover_limit_factor(0.0);
        self.set_takeover_reoccupy_factor(f32::from_bits(0x3f99_999a));
        if let Some((a, b)) = prop_f32_pair(h, 0x47e2_c501) {
            self.set_takeover_limit_factor(a);
            self.set_takeover_reoccupy_factor(b);
        }
        let mut f = f32::from_bits(0x3fc0_0000);
        prop_f32(h, 0x47e2_c502, &mut f);
        self.set_tunable_84(f);
        self.capacity_score_weight.set(1.0);
        self.state4_capacity_score_weight.set(f32::from_bits(0x3e4c_cccd));
        if let Some((a, b)) = prop_f32_pair(h, 0x47e2_c510) {
            self.capacity_score_weight.set(a);
            self.state4_capacity_score_weight.set(b);
        }
        self.aggregation_score_weight.set(10.0);
        self.subdivision_score_bonus.set(5.0);
        if let Some((a, b)) = prop_f32_pair(h, 0x47e2_c511) {
            self.aggregation_score_weight.set(a);
            self.subdivision_score_bonus.set(b);
        }
        let mut f = f32::from_bits(0x3e4c_cccd);
        prop_f32(h, 0x47e2_c530, &mut f);
        self.set_population_random_spread(f);
        self.set_population_range_min(f32::from_bits(0x3c23_d70a));
        self.set_population_range_max(f32::from_bits(0x3dcc_cccd));
        if let Some((a, b)) = prop_f32_pair(h, 0x47e2_c531) {
            self.set_population_range_min(a);
            self.set_population_range_max(b);
        }
        let mut b = true;
        prop_bool(h, 0x47e2_c540, &mut b);
        self.set_allow_higher_wealth(b);
        self.tunable_styles_mut().clear();
        if let Some(p) = h.get_property(0x47e2_c550) {
            let v = p.get_property_value_mut();
            self.tunable_styles_mut().extend_from_slice(&v.uint32_values());
        }
        if self.active_styles_ref().is_empty() {
            self.current_style_index.set(0);
            let t = self.tunable_styles_ref().clone();
            *self.active_styles_mut() = t;
        }
        let len = self.active_styles_ref().len() as u64;
        if i64::from(self.current_style_index.get().cast_signed()).cast_unsigned() >= len {
            self.current_style_index.set(0);
        }
        if self.years_between_style_changes() == 0 {
            let mut y = 40;
            self.set_years_between_style_changes(y);
            prop_i32(h, 0x47e2_c551, &mut y);
            self.set_years_between_style_changes(y);
        }
    }

    /// On the yearly message, counts up to the years between changes, then advances the style index by one. The index wraps to 0 when it reaches the style count. Always returns true.
    pub fn do_message_impl(&self, msg_type: u32) -> bool {
        if msg_type != MSG_TRACT_DEVELOPER_YEAR {
            return true;
        }
        let n = (self.years_since_style_change().cast_signed()).wrapping_add(1);
        self.set_years_since_style_change(n.cast_unsigned());
        if n < self.years_between_style_changes() {
            return true;
        }
        self.set_years_since_style_change(0);
        let next_style = (i64::from(self.current_style_index.get().cast_signed()).cast_unsigned()).wrapping_add(1);
        self.current_style_index.set(next_style.trunc::<u32>());
        let len = self.active_styles_ref().len() as u64;
        if len > next_style {
            return true;
        }
        self.current_style_index.set(0);
        true
    }

    /// Empties the list, returning each candidate from the back to the shared pool.
    pub fn clear_candidate_list(list: &mut Vec<CandidateLotRef>) {
        while let Some(c) = list.pop() {
            POOL.with(|p| p.borrow_mut().push(c));
        }
    }

    /// Static. Returns the candidate to the shared pool rather than freeing it.
    pub fn delete_candidate_lot(c: CandidateLotRef) {
        POOL.with(|p| p.borrow_mut().push(c));
    }

    /// sPool's size (for `NewCandidateLot` and the tests).
    pub fn pool_len() -> usize {
        POOL.with(|p| p.borrow().len())
    }

    /// Walks the tract's cells at the desirability map's tract shift, using the static iterator, and adds every lot found to the existing-lot list.
    pub fn list_existing_lots(&self) {
        let grid =
            self.developer().get_desirability_map().expect("GetDesirabilityMap null (the original does not test)");
        let shift = grid.get_tract_shift();
        walk_tract(&LIST_EXISTING_LOTS_IT, self.tract_x(), self.tract_z(), shift, |x, z| {
            if let Some(lot) = self.lots().get_lot(x, z, false) {
                self.existing_lots.borrow_mut().insert(lot_key(lot));
            }
        });
    }

    /// One lot of `FindExistingCapacity`: its capacity for the developer's type goes to one of two
    /// capacity fields (the second when the state is 4). The configuration's stage maxes
    /// `max_growth_stage`, and the building profile's value maxes the field after that. False when
    /// the lot has no building type (the one-lot case returns there).
    fn add_existing_capacity(&self, c: &mut CandidateLot, lot: &dyn LotInterface) -> bool {
        let sub = self.developer().get_sub_type();
        let cap = i32::from(
            lot.get_capacity_by_developer_type(BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()), true)
                .trunc::<u16>(),
        );
        if lot.get_state().0 == 4 {
            c.state4_capacity = c.state4_capacity.wrapping_add(cap);
        } else {
            c.capacity = c.capacity.wrapping_add(cap);
        }
        let stage = match lot.get_lot_configuration() {
            None => 0,
            Some(cfg) => i32::from(cfg.get_growth_stage().trunc::<u8>()),
        };
        if c.max_growth_stage < stage {
            c.max_growth_stage = stage;
        }
        let bt = lot.get_building_type(false);
        if bt == 0 {
            return false;
        }
        let profile = self.bds().get_building_profile(bt.cast_unsigned());
        if c.max_building_wealth < profile.wealth.cast_signed() {
            c.max_building_wealth = profile.wealth.cast_signed();
        }
        if lot.get_state().0 != 4 && profile.wealth < 32 {
            c.occupied_wealth_mask |= 1 << profile.wealth;
        }
        true
    }

    /// Runs only when the lot's stored capacity values are negative. Clears the capacity fields, then adds the lot (kinds 1, 2, 4) or every lot in its set (kind 3).
    pub fn find_existing_capacity(&self, c: &mut CandidateLot) {
        if c.state4_capacity >= 0 && c.capacity >= 0 {
            return;
        }
        c.capacity = 0;
        c.state4_capacity = 0;
        c.max_growth_stage = 0;
        c.max_building_wealth = 0;
        c.occupied_wealth_mask = 0;
        if (c.kind.wrapping_sub(1).cast_unsigned()) < 2 || c.kind == 4 {
            let lot = c.lot.clone().expect("CandidateLot without lot (the original does not test)");
            self.add_existing_capacity(c, &*lot);
            return;
        }
        if c.kind != 3 {
            return;
        }
        let lots: Vec<Rc<dyn LotInterface>> = c.lots.iter().map(|l| l.0.clone()).collect();
        for lot in &lots {
            self.add_existing_capacity(c, &**lot);
        }
    }

    /// Merges a candidate set: every lot of the set leaves the outcome table, is demolished and
    /// deleted, the built capacity drops by the candidate's capacity, then the merged lot is created
    /// on the rect (facing -1 for square configurations of purposes 5..8) and the terrain redrawn.
    /// Returns the merged lot, or `None` when none could be created.
    pub fn perform_aggregation(&self, c: &CandidateLot) -> Option<Rc<dyn LotInterface>> {
        let lots: Vec<Rc<dyn LotInterface>> = c.lots.iter().map(|l| l.0.clone()).collect();
        for lot in lots {
            self.lot_outcomes.borrow_mut().remove(&ByAddress(lot.clone()));
            let list = [lot.clone()];
            let demolition = ctx().demolition();
            demolition.demolish_lots(true, &list, Demolition_PrivilegeType(0), 0x800, false, None, None, None);
            self.lots().delete_lot(Some(&lot));
        }
        self.set_built_capacity(self.built_capacity().wrapping_sub(c.capacity));
        let mut out = None;
        let mut facing = c.facing;
        let purpose = self.developer().get_purpose();
        if (purpose.cast_unsigned()).wrapping_sub(5) <= 3 {
            let cfg = self.picked_configuration.borrow().clone().expect("+0x160 null (the original does not test)");
            let (mut a, mut b) = (0u32, 0u32);
            cfg.get_size(&mut a, &mut b);
            if a == b {
                facing = -1;
            }
        }
        let r = c.rect;
        self.lots().create_lot_if_possible(
            r.x1,
            r.y1,
            1i32.wrapping_sub(r.x1).wrapping_add(r.x2),
            r.y2.wrapping_add(1).wrapping_sub(r.y1),
            facing,
            &mut out,
            false,
            false,
            None,
        );
        if let Some(t) = ctx().try_terrain() {
            t.redisplay_terrain_rect(false, false, &r, 0);
        }
        out
    }

    /// Checks a lot configuration against the developer and returns the outcome. Checks run in this order and the first failure is returned:
    /// purpose (7), wealth (8), stage above the profile stage (14), style for purposes 1..3 (9: any active style, or only the current one), no building present (0), maximum capacity below the developer's limit unless the override flag is set (11), minimum capacity (skipped at stage 1, where the minimum counts as 0) above the threshold sum (13). Passing all gives success (27).
    /// The outcome is tallied in slot 7 of the outcome counts.
    pub fn is_lot_configuration_suitable(&self, cfg: &dyn LotConfigurationInterface) -> Outcome {
        let dev = self.developer();
        let purpose = dev.get_purpose();
        let outcome: i32 = 'o: {
            if !cfg.is_compatible_with_purpose_type(purpose) {
                break 'o 7;
            }
            if !cfg.is_compatible_with_wealth_type(dev.get_wealth()) {
                break 'o 8;
            }
            let stage = cfg.get_growth_stage().trunc::<u8>();
            if self.profile_stage() < i32::from(stage) {
                break 'o 14;
            }
            if (purpose.cast_unsigned()).wrapping_sub(1) <= 2 {
                let styles = self.active_styles_ref().clone();
                if !styles.is_empty() {
                    let ok = if self.one_style_at_a_time.get() == 0 {
                        styles.iter().any(|&s| cfg.is_compatible_with_style(s))
                    } else {
                        styles
                            .get(self.current_style_index.get() as usize)
                            .is_some_and(|&style| cfg.is_compatible_with_style(style))
                    };
                    if !ok {
                        break 'o 9;
                    }
                }
            }
            if cfg.get_primary_building_configuration_object().is_none() {
                break 'o 0;
            }
            let min = if stage == 1 { 0 } else { i32::from(cfg.get_min_building_capacity().trunc::<u16>()) };
            let max = i32::from(cfg.get_max_building_capacity().trunc::<u16>());
            if self.is_retry_lap() == 0 && self.demand_target() > max {
                break 'o 11;
            }
            if min > self.demand_limit().wrapping_add(self.tract_capacity()) {
                break 'o 13;
            }
            27
        };
        let mut counters = self.outcome_counters_mut();
        let slot = &mut counters[7][outcome.wrap::<usize>()];
        *slot = slot.wrapping_add(1);
        TractDeveloper_Outcome(outcome)
    }

    /// Does nothing if the rect is already complete. With facing -1, reads facing, size, location and rect from the lot. For facings 0..3, builds the rect from the location (the far corner) and the size, swapping the dimensions for facings 1 and 3.
    pub fn get_bounding_rect(c: &mut CandidateLot) {
        if c.rect.x1 >= 0 && c.rect.y1 >= 0 && c.rect.x2 >= 0 && c.rect.y2 >= 0 {
            return;
        }
        let (sx, sz) = (i32::from(c.size_x), i32::from(c.size_z));
        let (x, z) = (c.x, c.z);
        match c.facing {
            -1 => {
                let lot = c.lot.clone().expect("CandidateLot without lot (the original does not test)");
                c.facing = lot.get_facing();
                lot.get_size(&mut c.size_x, &mut c.size_z);
                lot.get_location(&mut c.x, &mut c.z);
                lot.get_bounding_rect(&mut c.rect);
            }
            1 => {
                c.rect.x1 = x.wrapping_add(1).wrapping_sub(sz);
                c.rect.x2 = x;
                c.rect.y1 = z.wrapping_add(1).wrapping_sub(sx);
                c.rect.y2 = z;
            }
            2 => {
                c.rect.x1 = x;
                c.rect.x2 = x.wrapping_add(sx).wrapping_sub(1);
                c.rect.y1 = z.wrapping_add(1).wrapping_sub(sz);
                c.rect.y2 = z;
            }
            3 => {
                c.rect.x1 = x;
                c.rect.x2 = x.wrapping_add(sz).wrapping_sub(1);
                c.rect.y1 = z;
                c.rect.y2 = z.wrapping_add(sx).wrapping_sub(1);
            }
            0 => {
                c.rect.x1 = x.wrapping_add(1).wrapping_sub(sx);
                c.rect.x2 = x;
                c.rect.y1 = z;
                c.rect.y2 = z.wrapping_add(sz).wrapping_sub(1);
            }
            _ => {}
        }
    }

    /// For each of the 4 required roads, checks the side (facing + i + 1) mod 4 for something in one of the candidate's three side lists. Returns false at the first side with nothing.
    pub fn test_for_corner_lot(cfg: &dyn LotConfigurationInterface, c: &CandidateLot) -> bool {
        let mut roads: Vec<bool> = Vec::new();
        cfg.get_required_roads(&mut roads);
        let f = c.facing;
        let (mut side_offset, mut base_offset, mut left_bias, mut right_bias) = (1i32, 2i32, -2i32, 5i32);
        for i in 0..4usize {
            if roads.get(i).copied().unwrap_or(false) {
                let raw_side = f.wrapping_add(side_offset);
                let side_adj = (if raw_side < 0 { 0 } else { raw_side }).wrapping_add(base_offset).wrapping_sub(f) & !3;
                let side_idx = f.wrapping_add(side_adj);
                let mut lane_off = left_bias.wrapping_sub(f).wrapping_sub(side_adj);
                if lane_off <= -5 {
                    lane_off = -4;
                }
                let probe_idx =
                    right_bias
                        .wrapping_add(side_idx.wrapping_sub(
                            f.wrapping_add(lane_off).wrapping_add(right_bias).wrapping_add(side_adj) & !3,
                        ))
                        .wrapping_sub(4);
                let k = (probe_idx as isize).cast_unsigned();
                if c.avenue_counts[k] == 0 && c.road_counts[k] == 0 && c.street_counts[k] == 0 {
                    return false;
                }
            }
            side_offset += 1;
            base_offset -= 1;
            left_bias -= 1;
            right_bias += 1;
        }
        true
    }

    /// Returns true when b's score is greater than a's.
    pub fn compare_candidate_lots(a: &CandidateLot, b: &CandidateLot) -> bool {
        b.score > a.score
    }

    /// Releases every candidate in the record by dropping its references, then empties the vector.
    pub fn free_build_attempt(r: &mut BuildAttemptRecord) {
        r.candidates.clear();
    }

    /// The `map[type].find((x >> shift, z >> shift))` of GetLastSuccessfulBuild/GetLastFailedBuild:
    /// the shift is the desirability map's of `SL::spBuildingDevelopmentSim->GetDeveloper(type)`.
    fn growth_record(&self, x: i32, z: i32, t: DeveloperType) -> Option<GrowthRecord> {
        if !self.growth_records.borrow().contains_key(&t) {
            return None;
        }
        let bds = ctx().building_development_sim();
        // A missing developer or desirability map is reported as no record instead of crashing.
        let dev = bds.get_developer_by_type(t)?;
        let shift = dev.get_desirability_map()?.get_tract_shift();
        let key = (x.wrapping_shr(shift.cast_unsigned()), z.wrapping_shr(shift.cast_unsigned()));
        self.growth_records.borrow().get(&t)?.get(&key).cloned()
    }

    /// Only active with `CheatDebugGrowth`. Returns a copy of the success half with the latest day (greater than 0) among the given types, not a reference into the map.
    pub fn get_last_successful_build(&self, x: i32, z: i32, types: &[DeveloperType]) -> Option<GrowthAttempt> {
        if !self.bds().cheat_debug_growth() {
            return None;
        }
        let mut best: Option<GrowthAttempt> = None;
        let mut best_day = 0u32;
        for &t in types {
            if let Some(r) = self.growth_record(x, z, t)
                && r.success.day > best_day
            {
                best_day = r.success.day;
                best = Some(r.success);
            }
        }
        best
    }

    /// Only active with `CheatDebugGrowth`. Returns a copy of the failed half when its day is not 0.
    pub fn get_last_failed_build(&self, x: i32, z: i32, t: DeveloperType) -> Option<GrowthAttempt> {
        if !self.bds().cheat_debug_growth() {
            return None;
        }
        let r = self.growth_record(x, z, t)?;
        if r.failed.day == 0 {
            return None;
        }
        Some(r.failed)
    }

    /// Walks the profile's tract with its own static iterator. Each lot in state 3 for 60 or more days, whose building matches the developer's purpose and occupant wealth, is abandoned (reason 6). Its capacity for the developer's type is summed and returned.
    pub fn decline_impl(&self, p: &GrowthProfile) -> i32 {
        let dev = p.developer.clone().expect("GrowthProfile without developer (the original does not test)");
        let grid = dev.get_desirability_map().expect("GetDesirabilityMap null (the original does not test)");
        let shift = grid.get_tract_shift();
        let mut total = 0i32;
        walk_tract(&DECLINE_IT, p.value_8, p.density_type, shift, |x, z| {
            let Some(lot) = self.lots().get_lot(x, z, false) else { return };
            if lot.get_state().0 != 3 {
                return;
            }
            if (lot.get_days_since_last_state_change().cast_unsigned()) < 60 {
                return;
            }
            let bt = lot.get_building_type(false);
            if bt == 0 {
                return;
            }
            let profile = self.bds().get_building_profile(bt.cast_unsigned());
            let wealth = lot.get_occupant_wealth().0.cast_signed();
            if profile.purpose.cast_signed() != dev.get_purpose() {
                return;
            }
            if wealth != dev.get_wealth() {
                return;
            }
            let sub = dev.get_sub_type();
            let cap = lot
                .get_capacity_by_developer_type(BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()), false)
                .trunc::<u16>();
            total = total.wrapping_add(i32::from(cap));
            let ld = self.lot_developer.borrow().clone().expect("+0x48 null (the original does not test)");
            ld.abandon_building(Some(&lot), Lot_VacateReason(6));
        });
        total
    }

    /// Updates population for the lots in the tract. Lots come from the profile's cell rect at the desirability map's shift.
    /// If there are any, a random generator is seeded with (x << 20) + (z << 4), and d = desirability * 0.01 in f32.
    /// For each lot with room, and with the developer's wealth and available capacity: f = max(0, (r + 1) * d), where r is uniform in a fixed symmetric range. If f >= 1, f becomes 1 - r2, with r2 in a fixed range.
    /// Population is the low 16 bits of cap * f, rounded to nearest with ties to even.
    pub fn update_population_impl(&self, p: &GrowthProfile) {
        let dev = p.developer.clone().expect("GrowthProfile without developer (the original does not test)");
        let grid = dev.get_desirability_map().expect("GetDesirabilityMap null (the original does not test)");
        let s = grid.get_tract_shift().cast_unsigned();
        let (x, z) = (p.value_8, p.density_type);
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        self.lots().get_lots_in_cell_rect(
            &mut lots,
            x.wrapping_shl(s),
            z.wrapping_shl(s),
            x.wrapping_add(1).wrapping_shl(s).wrapping_sub(1),
            z.wrapping_add(1).wrapping_shl(s).wrapping_sub(1),
            true,
        );
        if lots.is_empty() {
            return;
        }
        let desirability = grid.get_tract_value(p.value_8, p.density_type);
        let sub = dev.get_sub_type();
        let wealth = dev.get_wealth();
        let mut rng =
            Random::new(p.value_8.wrapping_shl(20).wrapping_add(p.density_type.wrapping_shl(4)).cast_unsigned());
        let d = f64::from(i32::from(desirability).to_f32_lossy() * f32::from_bits(0x3c23_d70a));
        for lot in &lots {
            if !lot.has_capacity() {
                continue;
            }
            if lot.get_occupant_wealth().0.cast_signed() != wealth {
                continue;
            }
            let cap = lot
                .get_available_capacity(BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()), false)
                .trunc::<u16>();
            if cap == 0 {
                continue;
            }
            let spread = self.population_random_spread();
            let r = rng.random_double_range_uniform(f64::from(-spread), f64::from(spread));
            let scaled = ((r + 1.0) * d).to_f32_lossy();
            let mut f = if 0.0f32 > scaled { 0.0f32 } else { scaled };
            if f >= 1.0 {
                let r2 = rng.random_double_range_uniform(
                    f64::from(self.population_range_min()),
                    f64::from(self.population_range_max()),
                );
                f = (1.0 - r2).to_f32_lossy();
            }
            let pop_bits = i32::from(cap).to_f32_lossy() * f + 12_582_912.0f32;
            lot.set_population(
                BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()),
                pop_bits.to_bits().trunc::<u16>(),
            );
        }
    }

    /// Keeps the current style index on the same style in the new list. Uses the last match. Otherwise keeps the old index if it fits, else 0. An index past the old list counts as no match.
    pub fn set_active_styles_impl(&self, styles: &[u32]) {
        let cur = self.current_style_index.get().cast_signed();
        let n = styles.len() as u64;
        let mut idx = if n > i64::from(cur).cast_unsigned() { cur } else { 0 };
        if n != 0 {
            let old = self.active_styles_ref().get((cur as isize).cast_unsigned()).copied();
            for (i, &s) in styles.iter().enumerate() {
                if Some(s) == old {
                    idx = i.trunc::<i32>();
                }
            }
        }
        *self.active_styles_mut() = styles.to_vec();
        self.current_style_index.set(idx.cast_unsigned());
    }

    /// Returns 0 with no active styles. Otherwise returns the style at the current (sign-extended) index, and 0 for an index past the end.
    pub fn get_current_style_impl(&self) -> i32 {
        let s = self.active_styles_ref();
        if s.is_empty() {
            return 0;
        }
        s.get((self.current_style_index.get().cast_signed() as isize).cast_unsigned())
            .copied()
            .unwrap_or(0)
            .cast_signed()
    }

    /// Writes format version 3 (u16): the index and year counter (i32), the one-style flag (u8), the active styles (u32 count, then each u32), and the years between changes (i32).
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        s.set_sint32(self.current_style_index.get().cast_signed());
        s.set_sint32(self.years_since_style_change().cast_signed());
        s.set_uint8(self.one_style_at_a_time.get());
        let styles = self.active_styles_ref().clone();
        s.set_uint32(styles.len().trunc::<u32>());
        for v in styles {
            s.set_uint32(v);
        }
        s.set_sint32(self.years_between_style_changes());
        !s.get_error()
    }

    /// Reads the same layout. Fails for a version above 3.
    /// Version 2 and later read the one-style flag (non-zero means true) and the styles. Earlier versions use one style at a time with the styles 0x2000, 0x2001, 0x2002. Version 3 reads the years.
    /// Returns true unless the stream has an error.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read_impl`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version > 3 {
            return Err(LoadError::UnsupportedVersion { expected: 3, got: u32::from(version) });
        }
        self.current_style_index.set(read_i32_checked(s)?.cast_unsigned());
        self.set_years_since_style_change(read_i32_checked(s)?.cast_unsigned());
        if version >= 2 {
            let mut b = 0u8;
            if !s.get_uint8(&mut b) {
                return Err(LoadError::StreamError);
            }
            self.one_style_at_a_time.set(u8::from(b != 0));
            // A style count beyond any real list is a corrupt save: stop before allocating it.
            let n = read_bounded_count(s, MAX_SAVED_STYLES)?;
            let mut styles = Vec::with_capacity(n as usize);
            for _ in 0..n {
                styles.push(read_u32_checked(s)?);
            }
            *self.active_styles_mut() = styles;
        } else {
            self.one_style_at_a_time.set(1);
            let mut styles = self.active_styles_mut();
            styles.resize(3, 0);
            styles[0] = 0x2000;
            styles[1] = 0x2001;
            styles[2] = 0x2002;
        }
        if version >= 3 {
            self.set_years_between_style_changes(read_i32_checked(s)?);
        }
        // A saved index that points past the saved style list restarts at the first style.
        if (self.current_style_index.get() as usize) >= self.active_styles_ref().len() {
            self.current_style_index.set(0);
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Initialises the developer; see [`Self::init_r8`].
    fn init_impl(&self) -> bool {
        self.init_r8()
    }

    /// Returns true at once when not initialized. Otherwise clears the initialized flag, removes this developer as an agent from the city simulator, releases the held services, unregisters and deletes every filter, frees the growth database, deletes the candidate lots and the whole candidate pool without pooling them, and empties both lists. Returns true.
    fn shutdown_impl(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.set_initialized(0);
        *self.ms2.borrow_mut() = None;
        let sim = ctx().city().get_simulator().expect("GetSimulator null (the original does not test)");
        let target = self.me.upgrade().map(|r| r as TargetRef);
        sim.remove_agent_by_target(target.as_ref());
        *self.city.borrow_mut() = None;
        *self.building_development_sim.borrow_mut() = None;
        *self.land_value_sim.borrow_mut() = None;
        *self.lot_developer.borrow_mut() = None;
        let lcm = self.lot_configuration_manager.borrow().clone();
        if let Some(lcm) = lcm {
            let filters: Vec<Rc<dyn LotConfigurationFilterInterface>> =
                self.filters.borrow().values().cloned().collect();
            for f in &filters {
                lcm.unregister_lot_configuration_filter(Some(f));
            }
            drop(filters);
            self.filters.borrow_mut().clear();
            *self.lot_configuration_manager.borrow_mut() = None;
        }
        *self.lot_manager.borrow_mut() = None;
        *self.plumbing_sim.borrow_mut() = None;
        *self.power_sim.borrow_mut() = None;
        *self.traffic_sim.borrow_mut() = None;
        *self.zone_manager.borrow_mut() = None;
        self.free_growth_database();
        self.candidates.borrow_mut().clear();
        POOL.with(|p| p.borrow_mut().clear());
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-31: ~TractDeveloper, Init, RecordBuildAttempt, ScoreCandidateLots, NewCandidateLot,
// FreeGrowthAttempt.
// ---------------------------------------------------------------------------------------------

/// Side weights for developer types 1 to 3 (type 1: 10, type 2: 0, type 3: -5).
pub const SIDE_WEIGHT_FD0: [f32; 3] = [10.0, 0.0, -5.0];
pub const SIDE_WEIGHT_FB8: [f32; 3] = [2.0, -5.0, -1.0];
pub const SIDE_WEIGHT_FA0: [f32; 3] = [1.0, -2.0, -1.0];
/// Agent name registered with the simulator.
pub const AGENT_NAME: &str = "cSC4TractDeveloper";
/// Init's `AddAgent` phases (6 and 7), flag 2.
pub const AGENT_PHASES: [i32; 2] = [6, 7];

thread_local! {
    /// Set once static initialisation has run.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// The copy of a `CandidateLot` that `RecordBuildAttempt` makes: every field is copied, including
/// the set, the four vectors and the rest.
fn copy_candidate(c: &CandidateLot) -> CandidateLot {
    CandidateLot {
        kind: c.kind,
        lot: c.lot.clone(),
        x: c.x,
        z: c.z,
        facing: c.facing,
        size_x: c.size_x,
        size_z: c.size_z,
        lots: c.lots.iter().map(|l| ByCreation(l.0.clone(), l.1)).collect(),
        capacity: c.capacity,
        state4_capacity: c.state4_capacity,
        max_growth_stage: c.max_growth_stage,
        max_building_wealth: c.max_building_wealth,
        occupied_wealth_mask: c.occupied_wealth_mask,
        score: c.score,
        rect: c.rect,
        bytes_5c: c.bytes_5c,
        subdivision_count: c.subdivision_count,
        street_counts: c.street_counts.clone(),
        road_counts: c.road_counts.clone(),
        avenue_counts: c.avenue_counts.clone(),
        rail_counts: c.rail_counts.clone(),
        road_required: c.road_required,
    }
}

impl TractDeveloper {
    /// Runs once: marks static initialisation done, reads the simulator tunables, and looks up each required city service (city, building development, land value, lot developer, lot configuration manager, lot manager, plumbing, power, traffic, zone manager), returning false if any is missing. With the simulator, registers the agent for types 6 and 7 at priority 2 and fetches the MS2 service (false if missing). Marks initialized. Without a simulator, returns false.
    pub fn init_r8(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        self.read_simulator_tunable_values();
        macro_rules! service {
            ($field:ident, $sp:expr) => {
                if self.$field.borrow().is_none() {
                    let Some(s) = $sp else { return false };
                    *self.$field.borrow_mut() = Some(s);
                }
            };
        }
        service!(city, ctx().try_city());
        service!(building_development_sim, ctx().try_building_development_sim());
        service!(land_value_sim, ctx().try_land_value_sim());
        service!(lot_developer, ctx().try_lot_developer());
        service!(lot_configuration_manager, ctx().try_lot_configuration_manager());
        service!(lot_manager, ctx().try_lot_manager());
        service!(plumbing_sim, ctx().try_plumbing_sim());
        service!(power_sim, ctx().try_power_sim());
        service!(traffic_sim, ctx().try_traffic_sim());
        service!(zone_manager, ctx().try_zone_manager());
        let Some(sim) = ctx().try_simulator() else { return false };
        let name = EngineString::from_str(AGENT_NAME);
        let target = self.me.upgrade().map(|r| r as TargetRef);
        for phase in AGENT_PHASES {
            sim.add_agent(target.as_ref(), phase, &name, 2);
        }
        if self.ms2.borrow().is_none() {
            let Some(ms2) = ctx().try_ms2() else { return false };
            *self.ms2.borrow_mut() = Some(ms2);
        }
        self.set_initialized(1);
        true
    }

    /// Only when the debug-growth cheat is on: records a build attempt holding the current configuration
    /// set, the growth fields, and a copy of every candidate lot.
    /// Unlike the original game, the configuration pointer is the address of this port's Rc, and the
    /// last field is 0 because the port has no equivalent data to dereference.
    pub fn record_build_attempt(&self) {
        let bds = self.building_development_sim.borrow().clone().expect("+0x30 null (the original crashes)");
        if !bds.cheat_debug_growth() {
            return;
        }
        let mut rec = BuildAttemptRecord {
            is_retry: self.is_retry_lap(),
            configurations: self.configurations.borrow().iter().map(|c| ByCreation(c.0.clone(), c.1)).collect(),
            ..Default::default()
        };
        let cfg = self.picked_configuration.borrow().as_ref().map_or(0, |c| Rc::as_ptr(c).cast::<()>() as u64);
        rec.state_words_38[0] = cfg.trunc::<u32>();
        rec.state_words_38[1] = (cfg >> 32) as u32;
        rec.state_words_38[2] = self.picked_building_type.get().cast_unsigned();
        rec.state_words_38[3] = self.last_land_value().cast_unsigned();
        rec.state_words_38[4] = self.min_building_capacity().cast_unsigned();
        rec.state_words_38[5] = self.max_building_capacity().cast_unsigned();
        rec.state_words_38[6] = 0;
        for c in self.candidates.borrow().iter() {
            rec.candidates.push(Rc::new(RefCell::new(copy_candidate(&c.borrow()))));
        }
        self.build_attempts.borrow_mut().push(rec);
    }

    /// Side weights come from the developer's type (types 1 to 3; others 0). For each candidate the score starts at 0, and kind 1 stays 0. Otherwise the score is capacity times the capacity weight plus lots in state 4 times the state weight, plus (set size - 1) times the kind 3 or kind 4 weight. When the rail weight is not 0, each side adds its weighted terms in order (float arithmetic, in that order).
    /// A mod answering the decision site `GrowthSideBonus` may widen the gate, for example to any non-zero side weight, so commercial (type 2, rail weight 0) candidates get their road and avenue score.
    pub fn score_candidate_lots(&self) {
        let dev = self.growth_developer.borrow().clone().expect("+0xc8 null (the original crashes)");
        let t = dev.get_type();
        let i = t.wrapping_sub(1).cast_unsigned();
        let (rail_w, avenue_w, road_w) = if i <= 2 {
            (SIDE_WEIGHT_FD0[i as usize], SIDE_WEIGHT_FB8[i as usize], SIDE_WEIGHT_FA0[i as usize])
        } else {
            (0.0, 0.0, 0.0)
        };
        // A known bug, kept as in the original: the side bonus is gated on the rail weight, which is 0 for commercial developers, so their candidates skip the road and avenue terms too.
        // The decision site `GrowthSideBonus` answers first when a mod subscribed ([`crate::extension::growth_side_bonus`]).
        let side_bonus = crate::extension::growth_side_bonus(t, rail_w, avenue_w, road_w);
        let cands: Vec<CandidateLotRef> = self.candidates.borrow().clone();
        for c in &cands {
            let mut c = c.borrow_mut();
            c.score = 0.0;
            let mut running: f32 = 0.0;
            if c.kind != 1 {
                self.find_existing_capacity(&mut c);
                running = c.capacity.to_f32_lossy() * self.capacity_score_weight.get()
                    + c.state4_capacity.to_f32_lossy() * self.state4_capacity_score_weight.get()
                    + c.score;
                c.score = running;
                if c.kind == 3 {
                    let n = (c.lots.len() as u64).wrapping_sub(1).to_f32_lossy();
                    running += n * self.aggregation_score_weight.get();
                    c.score = running;
                } else if c.kind == 4 {
                    running += self.subdivision_score_bonus.get();
                    c.score = running;
                }
            }
            if side_bonus {
                for k in 0..4 {
                    let a = c.road_counts[k].to_f32_lossy() * road_w;
                    let b = c.avenue_counts[k].to_f32_lossy() * avenue_w;
                    let s = b + a;
                    let d = c.rail_counts[k].to_f32_lossy() * rail_w + s;
                    running += d;
                    c.score = running;
                }
            }
        }
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::Scored);
    }

    /// When the pool is empty, creates ten new candidate lots. The last one is taken and set to the default candidate lot (all fields zero).
    pub fn new_candidate_lot() -> CandidateLotRef {
        let c = POOL.with(|p| {
            let mut p = p.borrow_mut();
            if p.is_empty() {
                for _ in 0..10 {
                    p.push(Rc::new(RefCell::new(CandidateLot::new())));
                }
            }
            p.pop().expect("sPool")
        });
        *c.borrow_mut() = CandidateLot::new();
        c
    }

    /// Frees each build attempt in the record's list (the list is kept), then empties the vector of vectors.
    pub fn free_growth_attempt(r: &mut GrowthAttempt) {
        for b in &mut r.build_attempts {
            Self::free_build_attempt(b);
        }
        r.outcome_counters.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-10a: FreeGrowthDatabase, IsLotSuitable, TakeOverAbandoned, ListPossibleLotConfigurations,
// cLotSizesFilter.
// ---------------------------------------------------------------------------------------------

/// Maps can-create-lot results 0 to 3 to outcomes 0, 4, 6 and 3. Results 4 and above (except 7 and 8) map to 0.
pub const CAN_CREATE_LOT_OUTCOME: [i32; 4] = [0, 4, 6, 3];

use framework::cast::*;
use framework::x86::cvttss2si;

/// Gets the fire protection grid from the fire protection simulator.
fn fire_protection_grid() -> Option<Rc<dyn SimGridInterface<u8>>> {
    ctx().fire_protection_sim().get_fire_protection_grid()
}

/// Lot configuration filter, one per (wealth, purpose) pair, used by `list_possible_lot_configurations`.
pub struct LotSizesFilter {
    /// The developer's wealth value (`GetWealth`).
    pub wealth: i32,
    /// The developer's purpose value (`GetPurpose`).
    pub purpose: i32,
}

/// Releases the shared reference held by the filter; nothing else needs cleanup.
impl Drop for LotSizesFilter {
    fn drop(&mut self) {}
}

impl Object for LotSizesFilter {
    // Interface queries return nothing, and reference counting is a no-op that never frees the filter (trait defaults).
}

impl LotConfigurationFilterInterface for LotSizesFilter {
    /// Accepts a configuration only if it is compatible with the purpose, then with the wealth.
    fn is_lot_configuration_included(&self, configuration: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        let cfg = configuration.expect("null configuration (the original does not test)");
        cfg.is_compatible_with_purpose_type(self.purpose) && cfg.is_compatible_with_wealth_type(self.wealth)
    }
}

impl TractDeveloper {
    /// Increments `outcome_counters[list][outcome]`.
    fn count_outcome(&self, list: usize, outcome: i32) {
        let mut v = self.outcome_counters_mut();
        let s = &mut v[list][outcome.cast_unsigned() as usize];
        *s = s.wrapping_add(1);
    }

    /// Walks the growth database in map order and frees the attempts on both halves of every growth record. The maps are kept.
    pub fn free_growth_database(&self) {
        for m in self.growth_records.borrow_mut().values_mut() {
            for r in m.values_mut() {
                Self::free_growth_attempt(&mut r.success);
                Self::free_growth_attempt(&mut r.failed);
            }
        }
    }

    /// Returns the suitability outcome for a lot. With remember, an outcome already stored is returned as is and not counted. Otherwise checks in order: the zone at the lot must fit the developer's construction profile (6); with remember, a livable lot changed less than 180 days ago gives 19; land value outside the profile's range (when either bound is set) gives 22, and the value is stored; state 2 or above gives 4; the lot's rect must be creatable (results 7 and 8 fail, others map through `CAN_CREATE_LOT_OUTCOME`); a lot with capacity needs no building (4), a building purpose of 5 (or 7 when the profile's flag is 6) gives 15, and with remember the stored wealth and purpose checks give 16 (higher wealth allowed when flagged); historical lots give 18; a stage below the profile's minimum (or equal, when wealth differs) gives 17; road access by developer purpose (6 to 8 organic, 1 the trip-length map, else the road-access check) gives 27 or 21. With remember the outcome is stored and counted.
    pub fn is_lot_suitable(&self, lot: &Rc<dyn LotInterface>, remember: bool) -> Outcome {
        let outcome = self.lot_suitability(lot, remember);
        let event = crate::sim_trace::GrowthEvent::LotSuitable { lot: &**lot, remember, outcome: outcome.0 };
        crate::sim_trace::growth(self, &event);
        outcome
    }

    /// The checks of [`Self::is_lot_suitable`].
    fn lot_suitability(&self, lot: &Rc<dyn LotInterface>, remember: bool) -> Outcome {
        if remember && let Some(o) = self.lot_outcomes.borrow().get(&ByAddress(lot.clone())) {
            return *o;
        }
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        let mut profile = BuildingDevelopmentSimulator_ConstructionProfile::default();
        self.developer().get_construction_info(&mut profile);
        let zm = self.zone_manager.borrow().clone().expect("+0x70 null (the original does not test)");
        let zone = i32::from(zm.get_zone_type(x, z).trunc::<i8>());
        let fits = crate::building_development_simulator::BuildingDevelopmentSimulator::building_fits_in_zone_static(
            profile.zone_category,
            zone.cast_unsigned(),
        );
        let outcome: i32 = 'o: {
            if !fits {
                break 'o 6;
            }
            if remember && lot.is_in_livable_state() && (lot.get_days_since_last_state_change().cast_unsigned()) < 180 {
                break 'o 19;
            }
            if profile.density_min != 0 || profile.density_max != 0 {
                let lvs = self.land_value_sim.borrow().clone().expect("+0x38 null (the original does not test)");
                let lv = lvs.get_land_value(x, z);
                if lv < profile.density_min || lv > profile.density_max {
                    self.set_last_land_value(i32::from(lv));
                    break 'o 22;
                }
            }
            let st = lot.get_state().0.cast_signed();
            if st == 2 || st > 4 {
                break 'o 4;
            }
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            let c = self.lots().can_create_lot(
                r.x1,
                r.y1,
                1i32.wrapping_sub(r.x1).wrapping_add(r.x2),
                1i32.wrapping_sub(r.y1).wrapping_add(r.y2),
                false,
                false,
                None,
            );
            if (c.wrapping_sub(7).cast_unsigned()) >= 2 {
                break 'o if (c.cast_unsigned()) <= 3 { CAN_CREATE_LOT_OUTCOME[c.wrap::<usize>()] } else { 0 };
            }
            if lot.has_capacity() {
                let bt = lot.get_building_type(false);
                if bt == 0 {
                    break 'o 4;
                }
                let p = self.bds().get_building_profile(bt.cast_unsigned());
                let [_, _, fe4, fe8] = self.construction_info.get();
                if p.purpose == 5 || (p.purpose == 7 && fe8 == 6) {
                    break 'o 15;
                }
                if remember {
                    let w = p.wealth.cast_signed();
                    let ok = if self.allow_higher_wealth() { fe4 >= w } else { fe4 == w };
                    if !ok || (fe4 <= w && p.purpose.cast_signed() != fe8) {
                        break 'o 16;
                    }
                }
                if lot.is_historical() {
                    break 'o 18;
                }
                if let Some(cfg) = lot.get_lot_configuration() {
                    let stage = i32::from(cfg.get_growth_stage().trunc::<u8>());
                    let fd8 = self.profile_stage();
                    let ok = if p.wealth.cast_signed() == fe4 { fd8 > stage } else { fd8 >= stage };
                    if !ok {
                        break 'o 17;
                    }
                }
            }
            let purpose = self.developer().get_purpose();
            let road = if (purpose.wrapping_sub(6).cast_unsigned()) < 3 {
                lot.has_organic_road_access(BuildingOccupant_PurposeType(purpose.cast_unsigned()))
            } else if purpose == 1 {
                let ts = self.traffic_sim.borrow().clone().expect("+0x68 null (the original does not test)");
                let g = ts.get_trip_length_map().expect("GetTripLengthMap null (the original does not test)");
                g.get_cell_value(x, z) != 0
            } else {
                lot.has_road_access()
            };
            if road { 27 } else { 21 }
        };
        if remember {
            self.lot_outcomes.borrow_mut().insert(ByAddress(lot.clone()), TractDeveloper_Outcome(outcome));
        }
        self.count_outcome(8, outcome);
        TractDeveloper_Outcome(outcome)
    }

    /// Takes over abandoned lots. Lots in the abandoned set (state 4, or state 3 with a wealthy enough building and poorer occupants) whose zone converts to the developer's type and that have capacity (else 15) and are suitable (outcome 18 or 27, else that outcome) become kind 1 candidates. Their available capacity (or capacity, for state 3) is recorded. Unless the ignore-caps cheat is on, the lot's configuration stage is checked against the caps of the building's developer (power 26, water 25) and of this developer (fire 23, park 24, which drops the candidate at once). Outcomes keep the maximum and are counted. If the total capacity exceeds the developer's limit, candidates are scored, sorted by score, and reoccupied (state 3 abandoned first, reason 5) until the lower limit is passed (27). Otherwise the candidates are cleared and the maximum outcome is returned (counted).
    pub fn take_over_abandoned(&self) -> Outcome {
        let dev = self.developer();
        let dev_type = dev.get_type();
        let sub = dev.get_sub_type();
        let f10c = self.built_capacity();
        let limit_a = self.demand_target().wrapping_sub(f10c).to_f32_lossy() * self.takeover_limit_factor();
        let limit_b = self.demand_limit().wrapping_sub(f10c).to_f32_lossy() * self.takeover_reoccupy_factor();
        let lots: Vec<Rc<dyn LotInterface>> = self.existing_lots.borrow().iter().map(|l| l.0.clone()).collect();
        let mut result: i32 = 1;
        let mut sum: i32 = 0;
        for lot in &lots {
            let state = lot.get_state().0.cast_signed();
            let occupant_wealth = lot.get_occupant_wealth().0.cast_signed();
            let bt = lot.get_building_type(false);
            let building_wealth =
                if bt != 0 { self.bds().get_building_profile(bt.cast_unsigned()).wealth.cast_signed() } else { 0 };
            let wealth = dev.get_wealth();
            if state != 4
                && (wealth > building_wealth || occupant_wealth >= wealth || state != 3 || !self.allow_higher_wealth())
            {
                continue;
            }
            let zone = ZoneManager_ZoneType(lot.get_zone_type().cast_unsigned());
            if crate::growth_developer::GrowthDeveloper::convert_zone_to_type(zone) != dev_type {
                continue;
            }
            let t = BuildingDevelopmentSimulator_DeveloperType(dev.get_sub_type().cast_unsigned());
            if lot.get_capacity_by_developer_type(t, true).trunc::<u16>() == 0 {
                self.count_outcome(1, 15);
                result = result.max(15);
                continue;
            }
            let o = self.is_lot_suitable(lot, false).0;
            if o != 18 && o != 27 {
                result = result.max(o);
                continue;
            }
            let c = Self::new_candidate_lot();
            {
                let mut cb = c.borrow_mut();
                cb.kind = 1;
                cb.lot = Some(lot.clone());
                let (mut lx, mut lz) = (0, 0);
                lot.get_location(&mut lx, &mut lz);
                cb.x = lx;
                cb.z = lz;
                let (mut sx, mut sz) = (0u8, 0u8);
                lot.get_size(&mut sx, &mut sz);
                cb.size_x = sx;
                cb.size_z = sz;
                cb.facing = lot.get_facing();
            }
            self.find_existing_capacity(&mut c.borrow_mut());
            let ts = BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned());
            let mut cap = c.borrow().state4_capacity;
            if cap == 0 {
                let a = lot.get_available_capacity(ts, true).trunc::<u16>();
                cap = i32::from(a);
                c.borrow_mut().state4_capacity = cap;
                if state == 3 && a == 0 {
                    cap = i32::from(lot.get_capacity_by_developer_type(ts, true).trunc::<u16>());
                    c.borrow_mut().state4_capacity = cap;
                }
            }
            let mut keep = cap > 0;
            if keep
                && !self.bds().cheat_ignore_caps()
                && let Some(cfg) = lot.get_lot_configuration()
            {
                let stage = cfg.get_growth_stage().trunc::<u8>();
                let bds = self.bds();
                let p = bds.get_building_profile(lot.get_building_type(false).cast_unsigned());
                let bdev = bds
                    .get_developer(BuildingOccupant_PurposeType(p.purpose), BuildingOccupant_WealthType(p.wealth))
                    .expect("GetDeveloper null (the original does not test)");
                let (cx, cz) = {
                    let cb = c.borrow();
                    (cb.x, cb.z)
                };
                if stage > bdev.get_power_supply_cap().trunc::<u8>() && !bds.cheat_ignore_power() {
                    let ps = self.power_sim.borrow().clone().expect("+0x60 null (the original does not test)");
                    let g = ps.get_powered_grid_mut().expect("GetPoweredGrid null (the original does not test)");
                    if g.get_cell_value(cx, cz) <= 1 {
                        self.count_outcome(1, 26);
                        result = result.max(26);
                        keep = false;
                    }
                }
                if stage > bdev.get_water_supply_cap().trunc::<u8>() && !bds.cheat_ignore_plumbing() {
                    let pl = self.plumbing_sim.borrow().clone().expect("+0x58 null (the original does not test)");
                    if !pl.is_cell_watered(cx, cz) {
                        self.count_outcome(1, 25);
                        result = result.max(25);
                        keep = false;
                    }
                }
                if stage > dev.get_fire_coverage_cap().trunc::<u8>() {
                    let g = fire_protection_grid().expect("GetFireProtectionGrid null (the original does not test)");
                    if g.get_cell_value(cx, cz) == 0 {
                        self.count_outcome(1, 23);
                        result = result.max(23);
                        keep = false;
                    }
                }
                if stage > dev.get_park_cap().trunc::<u8>() {
                    let aura = ctx().aura_sim();
                    let g = aura.get_park_map().expect("GetParkMap null (the original does not test)");
                    if g.get_cell_value(cx, cz) == 0 {
                        self.count_outcome(1, 24);
                        result = result.max(24);
                        keep = false;
                    }
                }
            }
            if !keep {
                Self::delete_candidate_lot(c);
                continue;
            }
            let f3c = c.borrow().state4_capacity;
            self.candidates.borrow_mut().push(c);
            sum = sum.wrapping_add(f3c);
        }
        if !self.candidates.borrow().is_empty() {
            if sum > cvttss2si(limit_a) {
                self.score_candidate_lots();
                let mut cands: Vec<CandidateLotRef> = self.candidates.borrow().clone();
                if !cands.is_empty() {
                    framework::libcxx::sort(&mut cands[..], |a, b| {
                        Self::compare_candidate_lots(&a.borrow(), &b.borrow())
                    });
                    *self.candidates.borrow_mut() = cands.clone();
                    let limit = cvttss2si(limit_b);
                    let ld = self.lot_developer.borrow().clone().expect("+0x48 null (the original does not test)");
                    let mut total: i32 = 0;
                    for c in &cands {
                        let lot = c.borrow().lot.clone().expect("candidate without lot (the original does not test)");
                        if lot.get_state().0 == 3 {
                            ld.abandon_building(Some(&lot), Lot_VacateReason(5));
                        }
                        ld.reoccupy_building(
                            Some(&lot),
                            BuildingDevelopmentSimulator_DeveloperType(sub.cast_unsigned()),
                        );
                        let f3c = c.borrow().state4_capacity;
                        self.set_built_capacity(self.built_capacity().wrapping_add(f3c));
                        total = total.wrapping_add(f3c);
                        if total > limit {
                            break;
                        }
                    }
                }
                Self::clear_candidate_list(&mut self.candidates.borrow_mut());
                self.count_outcome(1, 27);
                return TractDeveloper_Outcome(27);
            }
            Self::clear_candidate_list(&mut self.candidates.borrow_mut());
        }
        if result == 1 {
            self.count_outcome(1, 1);
        }
        TractDeveloper_Outcome(result)
    }

    /// Only when the debug-growth cheat is on. The attempt goes into the success half of the growth
    /// record when the success count is above 0, otherwise into the failed half, keyed by subtype and the
    /// developer's pair of values. An existing record is freed first, then receives the day, the fields,
    /// the attempt list and the counter vector.
    /// Unlike the original game, the growth developer reference is the address of this port's Rc.
    pub fn record_growth_attempt(&self) {
        if !self.bds().cheat_debug_growth() {
            return;
        }
        let success = self.built_capacity() > 0;
        let key = (self.tract_x(), self.tract_z());
        let t = BuildingDevelopmentSimulator_DeveloperType(self.developer().get_sub_type().cast_unsigned());
        if let Some(r) = self.growth_records.borrow_mut().get_mut(&t).and_then(|m| m.get_mut(&key)) {
            Self::free_growth_attempt(if success { &mut r.success } else { &mut r.failed });
        }
        let t = BuildingDevelopmentSimulator_DeveloperType(self.developer().get_sub_type().cast_unsigned());
        let build_attempts = self.build_attempts.borrow().clone();
        let f58 = self.outcome_counters_ref().clone();
        let mut recs = self.growth_records.borrow_mut();
        let r = recs.entry(t).or_default().entry(key).or_default();
        let a = if success { &mut r.success } else { &mut r.failed };
        a.day = self.sim_day();
        let p = self.recorded_developer.borrow().as_ref().map_or(0, |d| Rc::as_ptr(d).cast::<()>() as u64);
        a.attempt_words_0c[1] = p.trunc::<u32>();
        a.attempt_words_0c[2] = (p >> 32) as u32;
        let [w0, w1] = self.recorded_tract();
        a.attempt_words_0c[3] = w0.cast_unsigned();
        a.attempt_words_0c[4] = w1.cast_unsigned();
        for (i, v) in self.recorded_stats().iter().enumerate() {
            a.attempt_words_0c[5 + i] = (*v).cast_unsigned();
        }
        a.build_attempts = build_attempts;
        a.outcome_counters = f58;
    }

    /// Gets the filter for the developer's wealth and purpose, creating and registering it on first use. Collects matching configurations into a set (none gives 5). Each configuration goes through suitability, counted in the statistics, and the 27s are kept. Returns the largest outcome (0 for an empty set). The configurations are dropped when the set goes out of scope.
    pub fn list_possible_lot_configurations(&self) -> Outcome {
        let mut set: framework::libcxx::UnorderedSet<
            ByAddress<Rc<dyn LotConfigurationInterface>>,
            LotConfigurationHash,
        > = framework::libcxx::UnorderedSet::new();
        let dev = self.developer();
        let wealth = dev.get_wealth();
        let key = (wealth, dev.get_purpose());
        let lcm = self.lot_configuration_manager.borrow().clone().expect("+0x40 null (the original does not test)");
        let existing = self.filters.borrow().get(&key).cloned();
        let filter = if let Some(f) = existing {
            f
        } else {
            let f8 = dev.get_wealth();
            let fc = dev.get_purpose();
            let f: Rc<dyn LotConfigurationFilterInterface> = Rc::new(LotSizesFilter { wealth: f8, purpose: fc });
            self.filters.borrow_mut().insert(key, f.clone());
            lcm.register_lot_configuration_filter(Some(&f));
            f
        };
        if lcm.get_lot_configurations_by_filter(&mut set, Some(&filter)) == 0 {
            return TractDeveloper_Outcome(5);
        }
        let mut result = 0;
        for cfg in set.iter() {
            let o = self.is_lot_configuration_suitable(&*cfg.0).0;
            self.count_outcome(2, o);
            if o >= result {
                result = o;
            }
            if o == 27 {
                self.configurations.borrow_mut().insert(configuration_key(cfg.0.clone()));
            }
        }
        TractDeveloper_Outcome(result)
    }

    /// `FindNetworks`: one cell beside the rect. The network occupant of the street/road/rail/
    /// avenue/one-way/dirt mask 0xc4b counts, in each of the four vectors, at index `side`: the
    /// street (3) or dirt road (11) vector, the road (0) or one-way road (10) vector, the avenue
    /// (6) vector, and the rail (1) vector.
    fn count_networks(net: &dyn TrafficNetworkMapInterface, c: &mut CandidateLot, x: i32, z: i32, side: usize) {
        let Some(o) = net.find_network_occupant_of_type(x, z, 0xc4b, true) else { return };
        let t = NetworkManager_eNetworkType;
        if o.is_of_type(t(3)) || o.is_of_type(t(11)) {
            c.street_counts[side] = c.street_counts[side].wrapping_add(1);
        }
        if o.is_of_type(t(0)) || o.is_of_type(t(10)) {
            c.road_counts[side] = c.road_counts[side].wrapping_add(1);
        }
        if o.is_of_type(t(6)) {
            c.avenue_counts[side] = c.avenue_counts[side].wrapping_add(1);
        }
        if o.is_of_type(t(1)) {
            c.rail_counts[side] = c.rail_counts[side].wrapping_add(1);
        }
    }

    /// Checks the city's traffic network around the candidate's bounding rect; for kind 4 candidates the lot's own rect is used. The rect's four sides are each checked only when that side lies inside the city: above (y1 > 0), right (x2 < cell count X - 1), below (y2 < cell count Z - 1), left (x1 > 0). Only counters are incremented, and nothing is returned.
    pub fn find_networks(&self, c: &mut CandidateLot) {
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork null (the original does not test)");
        Self::get_bounding_rect(c);
        let mut r = GridRect { x1: c.rect.x1, y1: c.rect.y1, x2: c.rect.x2, y2: c.rect.y2 };
        if c.kind == 4 {
            c.lot.clone().expect("kind 4 without lot (the original does not test)").get_bounding_rect(&mut r);
        }
        let city = self.city.borrow().clone().expect("+0x28 null (the original does not test)");
        if r.y1 > 0 {
            for x in r.x1..=r.x2 {
                Self::count_networks(&*net, c, x, r.y1.wrapping_sub(1), 0);
            }
        }
        if r.x2 < city.cell_count_x().wrapping_sub(1) {
            for z in r.y1..=r.y2 {
                Self::count_networks(&*net, c, r.x2.wrapping_add(1), z, 1);
            }
        }
        if r.y2 < city.cell_count_z().wrapping_sub(1) {
            for x in r.x1..=r.x2 {
                Self::count_networks(&*net, c, x, r.y2.wrapping_add(1), 2);
            }
        }
        if r.x1 > 0 {
            for z in r.y1..=r.y2 {
                Self::count_networks(&*net, c, r.x1.wrapping_sub(1), z, 3);
            }
        }
    }

    /// Counted in the compatibility statistics. Checks, returning the first failing outcome: existing capacity first; the configuration's size must equal the candidate's (else 0, counted as 5); the zone at the candidate's location must be compatible (6); the stage must be above the configuration's minimum (at least the minimum when the configuration does not take wealth) (12); the slope must lie within the configuration's range (10; NaN passes). The slope comes from the lot, or from the lot developer's area slope when there is no lot.
    /// Unless the ignore-caps cheat is on, a stage above the developer's caps needs power (26, unless the ignore-power cheat is on), water (25, unless the ignore-plumbing cheat is on), fire coverage (23) and a park (24) at the cell. A type 3 developer gets 27.
    /// Otherwise, if any of the first three required roads is set, or the fourth flag is false, the corner-lot test runs (false: 21; true: 27, and the candidate's road-required flag is set when a road was needed). With the fourth flag true and no roads, the result is 21. Missing road bits count as false.
    pub fn is_lot_configuration_compatible(
        &self,
        cfg: &dyn LotConfigurationInterface,
        c: &mut CandidateLot,
        p4: bool,
    ) -> Outcome {
        let (x, z) = (c.x, c.z);
        self.find_existing_capacity(c);
        let (mut sx, mut sz) = (0u32, 0u32);
        cfg.get_size(&mut sx, &mut sz);
        let done = |counted: i32, ret: i32| {
            self.count_outcome(11, counted);
            TractDeveloper_Outcome(ret)
        };
        if sx != u32::from(c.size_x) || sz != u32::from(c.size_z) {
            return done(5, 0);
        }
        let zm = self.zone_manager.borrow().clone().expect("+0x70 null (the original does not test)");
        if !cfg.is_compatible_with_zone_type(zm.get_zone_type(x, z)) {
            return done(6, 6);
        }
        let stage = cfg.get_growth_stage().trunc::<u8>();
        let ok = if cfg.is_compatible_with_wealth_type(c.max_building_wealth) {
            c.max_growth_stage < i32::from(stage)
        } else {
            c.max_growth_stage <= i32::from(stage)
        };
        if !ok {
            return done(12, 12);
        }
        // No Kick Out: an occupied building of a wealth the new configuration does not take is not replaced. The
        // decision site `GrowthReplaceOccupied` answers first when a mod subscribed
        // ([`crate::extension::growth_replace_occupied`]).
        let cfg_wealth_mask =
            || (0..32).filter(|&w| cfg.is_compatible_with_wealth_type(w)).fold(0u32, |m, w| m | 1 << w);
        if !crate::extension::growth_replace_occupied(c.occupied_wealth_mask, cfg_wealth_mask) {
            return done(12, 12);
        }
        let slope = match c.lot.clone() {
            None => {
                let ld = self.lot_developer.borrow().clone().expect("+0x48 null (the original does not test)");
                ld.get_area_slope(&c.rect, false)
            }
            Some(lot) => lot.get_slope(),
        };
        let min = cfg.get_minimum_slope();
        let max = cfg.get_maximum_slope();
        if min > slope || slope > max {
            return done(10, 10);
        }
        let bds = self.bds();
        let dev = self.developer();
        if !bds.cheat_ignore_caps() {
            if stage > dev.get_power_supply_cap().trunc::<u8>() && !bds.cheat_ignore_power() {
                let ps = self.power_sim.borrow().clone().expect("+0x60 null (the original does not test)");
                let g = ps.get_powered_grid_mut().expect("GetPoweredGrid null (the original does not test)");
                if g.get_cell_value(x, z) <= 1 {
                    return done(26, 26);
                }
            }
            if stage > dev.get_water_supply_cap().trunc::<u8>() && !bds.cheat_ignore_plumbing() {
                let pl = self.plumbing_sim.borrow().clone().expect("+0x58 null (the original does not test)");
                if !pl.is_cell_watered(x, z) {
                    return done(25, 25);
                }
            }
            if stage > dev.get_fire_coverage_cap().trunc::<u8>() {
                let g = fire_protection_grid().expect("GetFireProtectionGrid null (the original does not test)");
                if g.get_cell_value(x, z) == 0 {
                    return done(23, 23);
                }
            }
            if stage > dev.get_park_cap().trunc::<u8>() {
                let aura = ctx().aura_sim();
                let g = aura.get_park_map().expect("GetParkMap null (the original does not test)");
                if g.get_cell_value(x, z) == 0 {
                    return done(24, 24);
                }
            }
        }
        if dev.get_type() == 3 {
            return done(27, 27);
        }
        let mut roads: Vec<bool> = Vec::new();
        cfg.get_required_roads(&mut roads);
        let required = (0..3).any(|i| roads.get(i).copied().unwrap_or(false));
        if !required && p4 {
            return done(21, 21);
        }
        if !Self::test_for_corner_lot(cfg, c) {
            return done(21, 21);
        }
        if required {
            c.road_required = 1;
        }
        done(27, 27)
    }

    /// The lots of `existing_lots` and the configurations of `configurations`, in set order (a
    /// snapshot:
    /// the calls below do not change them).
    fn existing_lots_snapshot(&self) -> Vec<Rc<dyn LotInterface>> {
        self.existing_lots.borrow().iter().map(|l| l.0.clone()).collect()
    }

    fn configurations_snapshot(&self) -> Vec<Rc<dyn LotConfigurationInterface>> {
        self.configurations.borrow().iter().map(|c| c.0.clone()).collect()
    }

    /// Stage-to-zone fit check with the same three masks as the building development simulator's version. It is repeated here because the developer's simulator reference is an interface that tests supply as a fake.
    fn growth_stage_fits_in_zone(stage: i32, zone: u32) -> bool {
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

    /// Counted in the existing-lot statistics. For each lot in the abandoned set: checks remembered suitability and state (an outcome other than 6 with a state other than 3 sets a status flag), and reads its location. A suitable lot (27) is tried against each configuration of exact size whose stage fits the zone (else 6) and whose slope range holds the lot's slope (else 10). Each try builds an existing candidate (lot, location, size, facing), checked by `find_networks` and configuration compatibility. The first 27 is kept for the next lot; the others are discarded. Returns the largest outcome (0 with no lots).
    /// Sets here are ordered by the address of each object's Rc, so visit order and which candidate comes first can differ from a heap-ordered set.
    pub fn list_candidate_lots_existing(&self) -> Outcome {
        let mut result: i32 = 0;
        let cfgs = self.configurations_snapshot();
        for lot in self.existing_lots_snapshot() {
            let o = self.is_lot_suitable(&lot, true).0;
            let state = lot.get_state().0.cast_signed();
            if o != 6 && state != 3 {
                self.set_non_abandoned_flag(1);
            }
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            if o != 27 {
                if o > result {
                    result = o;
                }
                continue;
            }
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            let slope = lot.get_slope();
            for cfg in &cfgs {
                let (mut cx, mut cz) = (0u32, 0u32);
                cfg.get_size(&mut cx, &mut cz);
                if cx != u32::from(sx) || cz != u32::from(sz) {
                    self.count_outcome(3, 5);
                    result = result.max(5);
                    continue;
                }
                let stage = i32::from(cfg.get_growth_stage().trunc::<u8>());
                let zm = self.zone_manager.borrow().clone().expect("+0x70 null (the original does not test)");
                let zone = zm.get_zone_type(lx, lz);
                if !Self::growth_stage_fits_in_zone(stage, zone.cast_unsigned()) {
                    self.count_outcome(3, 6);
                    result = result.max(6);
                    continue;
                }
                let min = cfg.get_minimum_slope();
                let max = cfg.get_maximum_slope();
                if !(slope >= min && max >= slope) {
                    self.count_outcome(3, 10);
                    result = result.max(10);
                    continue;
                }
                let c = Self::new_candidate_lot();
                {
                    let mut cb = c.borrow_mut();
                    cb.kind = 2;
                    cb.lot = Some(lot.clone());
                    let (mut x, mut z) = (0, 0);
                    lot.get_location(&mut x, &mut z);
                    cb.x = x;
                    cb.z = z;
                    cb.size_x = sx;
                    cb.size_z = sz;
                    cb.facing = lot.get_facing();
                }
                self.find_networks(&mut c.borrow_mut());
                let o2 = self.is_lot_configuration_compatible(&**cfg, &mut c.borrow_mut(), false).0;
                if o2 > result {
                    result = o2;
                }
                if o2 == 27 {
                    self.candidates.borrow_mut().push(c);
                    self.count_outcome(3, 27);
                    break;
                }
                Self::delete_candidate_lot(c);
            }
        }
        TractDeveloper_Outcome(result)
    }

    /// Counted in the aggregation-legality statistics. Returns false without counting if the candidate's bounding rect has a negative corner or runs past the city's cell counts. Every cell in the rect (x outer, z inner) must hold a lot that is suitable (27, and 21 is also accepted) and of the same zone type as the first lot's (a mismatch is counted as 6); these lots go into the candidate's set. Legal only when some suitable lot faces the candidate's direction (else 21 counted), the set holds more than one lot, and every lot's rect lies inside the candidate's (else 3 counted). Then counts 27 and returns true.
    pub fn is_aggregation_legal(&self, c: &mut CandidateLot) -> bool {
        Self::get_bounding_rect(c);
        if c.rect.x1 < 0 || c.rect.y1 < 0 {
            return false;
        }
        let city = self.city.borrow().clone().expect("+0x28 null (the original does not test)");
        if c.rect.x2 >= city.cell_count_x() {
            return false;
        }
        if c.rect.y2 >= city.cell_count_z() {
            return false;
        }
        let r = GridRect { x1: c.rect.x1, y1: c.rect.y1, x2: c.rect.x2, y2: c.rect.y2 };
        if r.x1 > r.x2 {
            self.count_outcome(9, 21);
            return false;
        }
        let mut zone: i32 = 0;
        let mut faces = false;
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                let Some(lot) = self.lots().get_lot(x, z, false) else { return false };
                let o = self.is_lot_suitable(&lot, true).0;
                if o == 27 {
                    if lot.get_facing() == c.facing {
                        faces = true;
                    }
                } else if o != 21 {
                    return false;
                }
                if zone == 0 {
                    zone = lot.get_zone_type();
                }
                if lot.get_zone_type() != zone {
                    self.count_outcome(9, 6);
                    return false;
                }
                c.lots.insert(lot_key(lot));
            }
        }
        if !faces {
            self.count_outcome(9, 21);
            return false;
        }
        if c.lots.len() <= 1 {
            self.count_outcome(9, 3);
            return false;
        }
        for l in &c.lots {
            let mut lr = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            l.0.get_bounding_rect(&mut lr);
            if lr.y1 < c.rect.y1 || lr.y2 > c.rect.y2 || lr.x1 < c.rect.x1 || lr.x2 > c.rect.x2 {
                self.count_outcome(9, 3);
                return false;
            }
        }
        self.count_outcome(9, 27);
        true
    }

    /// A kind-3 candidate of `ListCandidateLots_Aggregation`: the configuration's size, the lot's
    /// facing and location.
    fn aggregation_candidate(lot: &dyn LotInterface, cx: u32, cz: u32) -> CandidateLotRef {
        let c = Self::new_candidate_lot();
        {
            let mut cb = c.borrow_mut();
            cb.kind = 3;
            cb.size_x = cx.trunc::<u8>();
            cb.size_z = cz.trunc::<u8>();
            cb.facing = lot.get_facing();
            let (mut x, mut z) = (0, 0);
            lot.get_location(&mut x, &mut z);
            cb.x = x;
            cb.z = z;
        }
        c
    }

    /// Counted in the aggregation statistics. For each lot in the abandoned set, reads its size, location and slope (no suitability check). For each configuration at least as large on both axes and larger on at least one (otherwise 5 counted): if the stage fits the zone (else 6) and the slope range holds (NaN passes; else 10), two aggregation candidates of the configuration's size are built. The first sits at the lot's location; the second is shifted back by the x-size difference along the facing (0: x+, 1: z+, 2: x-, 3: z-) and has its flag set to -1. Both go through `find_networks`, aggregation legality and configuration compatibility. A 27 is kept (counted and returned as 27); the others are discarded. Failures other than the second candidate's raise the result to 5, while the counters keep 6, 10 and 5.
    /// Sets here are ordered by the address of each Rc (see `list_candidate_lots_existing`).
    pub fn list_candidate_lots_aggregation(&self) -> Outcome {
        let mut result: i32 = 0;
        let cfgs = self.configurations_snapshot();
        for lot in self.existing_lots_snapshot() {
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            let slope = lot.get_slope();
            for cfg in &cfgs {
                let (mut cx, mut cz) = (0u32, 0u32);
                cfg.get_size(&mut cx, &mut cz);
                if !(u32::from(sx) <= cx && u32::from(sz) <= cz && (u32::from(sx) != cx || u32::from(sz) != cz)) {
                    self.count_outcome(4, 5);
                    result = result.max(5);
                    continue;
                }
                let stage = i32::from(cfg.get_growth_stage().trunc::<u8>());
                let zm = self.zone_manager.borrow().clone().expect("+0x70 null (the original does not test)");
                let zone = zm.get_zone_type(lx, lz);
                if !Self::growth_stage_fits_in_zone(stage, zone.cast_unsigned()) {
                    self.count_outcome(4, 6);
                    result = result.max(5);
                    continue;
                }
                let min = cfg.get_minimum_slope();
                let max = cfg.get_maximum_slope();
                if min > slope || slope > max {
                    self.count_outcome(4, 10);
                    result = result.max(5);
                    continue;
                }
                let c1 = Self::aggregation_candidate(&*lot, cx, cz);
                self.find_networks(&mut c1.borrow_mut());
                let kept = self.is_aggregation_legal(&mut c1.borrow_mut())
                    && self.is_lot_configuration_compatible(&**cfg, &mut c1.borrow_mut(), false).0 == 27;
                if kept {
                    self.candidates.borrow_mut().push(c1);
                    self.count_outcome(4, 27);
                    result = 27;
                } else {
                    Self::delete_candidate_lot(c1);
                    result = result.max(5);
                }
                let c2 = Self::aggregation_candidate(&*lot, cx, cz);
                {
                    let mut cb = c2.borrow_mut();
                    let d = (cx.cast_signed()).wrapping_sub(i32::from(sx));
                    if d > 0 {
                        match cb.facing {
                            0 => cb.x = cb.x.wrapping_add(d),
                            1 => cb.z = cb.z.wrapping_add(d),
                            2 => cb.x = cb.x.wrapping_sub(d),
                            3 => cb.z = cb.z.wrapping_sub(d),
                            _ => {}
                        }
                    }
                    cb.rect.y1 = -1;
                }
                self.find_networks(&mut c2.borrow_mut());
                let kept = self.is_aggregation_legal(&mut c2.borrow_mut())
                    && self.is_lot_configuration_compatible(&**cfg, &mut c2.borrow_mut(), false).0 == 27;
                if kept {
                    self.candidates.borrow_mut().push(c2);
                    self.count_outcome(4, 27);
                    result = 27;
                } else {
                    Self::delete_candidate_lot(c2);
                }
            }
        }
        TractDeveloper_Outcome(result)
    }

    /// Counted in the subdivision statistics. For each lot in the abandoned set, reads size, location and slope, then checks suitability; a suitability outcome other than 27 raises the result to that outcome. A suitable lot is tried against each configuration that divides it along x (same z size, smaller x that divides the lot's x evenly; otherwise counted as 3). A stage that fits the zone (else 6) and a slope range that holds (NaN passes; else 10) give a subdivision candidate (lot, configuration size, lot facing and location, factor = lot x / configuration x), checked by `find_networks` and configuration compatibility. A 27 is kept (counted, result 27); the others are discarded. A configuration with zero x size would divide by zero and panics here.
    /// Sets here are ordered by the address of each Rc (see `list_candidate_lots_existing`).
    // The lot-size test keeps the original's order, so `sx % cx` runs in exactly the same cases.
    #[allow(clippy::nonminimal_bool)]
    pub fn list_candidate_lots_subdivision(&self) -> Outcome {
        let mut result: i32 = 0;
        let cfgs = self.configurations_snapshot();
        for lot in self.existing_lots_snapshot() {
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            let slope = lot.get_slope();
            let o = self.is_lot_suitable(&lot, true).0;
            if o != 27 {
                if o >= result {
                    result = o;
                }
                continue;
            }
            let (sx, sz) = (u32::from(sx), u32::from(sz));
            for cfg in &cfgs {
                let (mut cx, mut cz) = (0u32, 0u32);
                cfg.get_size(&mut cx, &mut cz);
                if sx < cx || sz < cz || (sx == cx && sz == cz) || sx % cx != 0 || sz != cz {
                    self.count_outcome(5, 3);
                    result = result.max(3);
                    continue;
                }
                let stage = i32::from(cfg.get_growth_stage().trunc::<u8>());
                let zm = self.zone_manager.borrow().clone().expect("+0x70 null (the original does not test)");
                let zone = zm.get_zone_type(lx, lz);
                if !Self::growth_stage_fits_in_zone(stage, zone.cast_unsigned()) {
                    self.count_outcome(5, 6);
                    result = result.max(6);
                    continue;
                }
                let min = cfg.get_minimum_slope();
                let max = cfg.get_maximum_slope();
                if min > slope || slope > max {
                    self.count_outcome(5, 10);
                    result = result.max(10);
                    continue;
                }
                let n = sx / cx;
                let c = Self::new_candidate_lot();
                {
                    let mut cb = c.borrow_mut();
                    cb.kind = 4;
                    cb.lot = Some(lot.clone());
                    cb.size_x = cx.trunc::<u8>();
                    cb.size_z = cz.trunc::<u8>();
                    cb.facing = lot.get_facing();
                    let (mut x, mut z) = (0, 0);
                    lot.get_location(&mut x, &mut z);
                    cb.x = x;
                    cb.z = z;
                    cb.subdivision_count = n.trunc::<u8>();
                }
                self.find_networks(&mut c.borrow_mut());
                if self.is_lot_configuration_compatible(&**cfg, &mut c.borrow_mut(), false).0 == 27 {
                    self.candidates.borrow_mut().push(c);
                    self.count_outcome(5, 27);
                    result = 27;
                } else {
                    Self::delete_candidate_lot(c);
                }
            }
        }
        TractDeveloper_Outcome(result)
    }
}

/// Drop: frees the growth records, the build attempts, the filter map, the outcome map, the candidate vector and the sets, through their own drops. Nothing is released explicitly.
/// Ficha R-O0-10b covers `IsBuildingCompatible`, `PickBuilding`, `PerformSubdivision`, Build, `BuildFarm` and the file's static initializer (sRandom).///
/// Salt XOR-ed into the random seed; used alone when the date's julian day is 0.
pub const RANDOM_SEED_XOR: u32 = 0x4c09_c113;
/// Property ID of the building exemplar's monopoly flag, read by `PickBuilding` and `IsBuildingCompatible`.
const PROP_BUILDING_MONOPOLY_FLAG: u32 = 0x2781_283f;
/// Property ID of the farm building's list of lot configuration IDs, read by `BuildFarm`.
const PROP_FARM_LOT_CONFIGURATIONS: u32 = 0x29b5_5f73;

thread_local! {
    /// Random generator for this file. There is one per thread (the game draws only from the simulation thread), seeded by the clock on first use if the static initializer has not run. The seed comes from the clock either way.
    static RANDOM: RefCell<Option<Random>> = const { RefCell::new(None) };
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    RANDOM.with(|s| {
        let mut g = s.borrow_mut();
        f(g.get_or_insert_with(|| {
            Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
                ::av_lib::lot_base_texture_occupant::local_now(),
                RANDOM_SEED_XOR,
            ))
            .game_static()
        }))
    })
}

/// Replaces `sRandom` (the static initializer's construction; tests fix the seed with it).
pub fn set_s_random(r: Random) {
    RANDOM.with(|s| *s.borrow_mut() = Some(r.game_static()));
}

/// Static initializer: header constants are consts in this port, the pool starts empty (its thread-local drop runs at exit), and the random generator is seeded from local time: the Julian day times 86400 (a program-start generator subtracts no reference date), plus hours times 3600, minutes times 60 and seconds, XOR-ed with the salt (the salt alone when the day is 0).
pub fn global_sub_i_tract_developer() {
    POOL.with(|p| p.borrow_mut().clear());
    set_s_random(Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
        ::av_lib::lot_base_texture_occupant::local_now(),
        RANDOM_SEED_XOR,
    )));
}

/// `SL::spRM->GetResource(key`, 0xa52160f5 cISCResExemplar, &out, 0, 0) (slot 3): None when it fails.
fn rm_exemplar(key: &PersistResourceKey) -> Option<Rc<dyn ResExemplarInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
    let any = rm.get_resource(key, IID_ISC_RES_EXEMPLAR)?;
    any.role::<dyn ResExemplarInterface>()
}

/// Building family IDs of a lot configuration object, walked by `pick_building`.
fn object_families(o: &LotConfigObject) -> Vec<u32> {
    o.ids.clone()
}

fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

impl TractDeveloper {
    /// Returns the styles a building of purpose is checked against: none without active styles or for purposes outside 1 to 3; otherwise the current year's style, whatever the style mode (a known bug, kept as in the original).
    /// The rule `building_style_check` may make every active style count when all styles are built at once, as lot configuration checks already do ([`crate::extension::building_style_check`]).
    pub fn building_check_styles(&self, purpose: u32) -> Vec<u32> {
        let styles = self.active_styles_ref();
        let check = crate::extension::with_rules(crate::extension::building_style_check);
        if styles.is_empty() || purpose.wrapping_sub(1) > 2 {
            Vec::new()
        } else if check == framework::extension::rules::StyleCheck::ActiveStyles && self.one_style_at_a_time.get() == 0
        {
            styles.clone()
        } else {
            vec![styles[(self.current_style_index.get().cast_signed() as isize).cast_unsigned()]]
        }
    }

    fn ld(&self) -> Rc<dyn LotDeveloperInterface> {
        self.lot_developer.borrow().clone().expect("+0x48 null (the original does not test)")
    }

    /// Returns the outcome for a building type. Checks in order: its purpose against the developer's purpose (7), and its wealth against the developer's wealth (8). With active styles and purposes 1 to 3, the current style must be an occupant group of the building's exemplar (9). Capacity (16-bit) below the developer's minimum gives 11, above its maximum gives 13. Then the exemplar's monopoly flag (false without an exemplar) and monopoly use: 0 or 1 gives 2 when the flag is set, else 27; 2 gives 27 when the flag is set, else 2; others give 27. Each outcome is counted.
    /// The styles tested are those of `building_check_styles` (the rule `building_style_check`).
    pub fn is_building_compatible(&self, building_type: u32) -> Outcome {
        let bds = self.bds();
        let profile = bds.get_building_profile(building_type);
        let dev = self.developer();
        let outcome = 'o: {
            if profile.purpose.cast_signed() != dev.get_purpose() {
                break 'o 7;
            }
            if profile.wealth.cast_signed() != dev.get_wealth() {
                break 'o 8;
            }
            let styles = self.building_check_styles(profile.purpose);
            if !styles.is_empty() {
                let mut key = zero_key();
                bds.get_building_key_from_type(building_type, &mut key);
                if !styles.iter().any(|&s| ::av_lib::occupant::Occupant::is_occupant_group_of_key(&key, s)) {
                    break 'o 9;
                }
            }
            let cap = i32::from(profile.word_8.trunc::<u16>());
            if self.min_building_capacity() > cap {
                break 'o 11;
            }
            if self.max_building_capacity() < cap {
                break 'o 13;
            }
            let mut flag = false;
            let mut key = zero_key();
            bds.get_building_key_from_type(building_type, &mut key);
            if let Some(ex) = rm_exemplar(&key) {
                let h =
                    ex.as_isc_property_holder().expect("exemplar without property holder (the original does not test)");
                prop_bool(&*h, PROP_BUILDING_MONOPOLY_FLAG, &mut flag);
            }
            match dev.get_monopoly_use().cast_unsigned() {
                0 | 1 => {
                    if flag {
                        2
                    } else {
                        27
                    }
                }
                2 => {
                    if flag {
                        27
                    } else {
                        2
                    }
                }
                _ => 27,
            }
        };
        self.count_outcome(12, outcome);
        TractDeveloper_Outcome(outcome)
    }

    /// Returns the outcome of picking a building for the candidate. Finds existing capacity first. The style is 0x3000 when the lot developer needs an anchor building for the rect and purpose. Otherwise a style is drawn from the developer's style percentages (random 0 to 100, each percentage rounded to hundredths with f32 magic-number rounding, subtracted in key order; 0 if none takes it).
    /// Each configuration compatible with that style (else counted in the style statistics) and whose configuration compatibility is 27 goes into a set; an empty set gives 0. One configuration is drawn at random, and its capacity bounds come from the developer's minimum and maximum values and the candidate's size (kind 4 divides by the candidate's factor).
    /// Each building family of the configuration's primary object yields building types. Each type passes the style group check (counted) and `is_building_compatible`; 27 goes into one set, and 2 with monopoly use 1 goes into another. A type is drawn at random from the first set, or from a copy of the second (keeping multi-insertion order). The chosen type goes to the candidate and gives 27. When both sets are empty, the last outcome seen is returned (0 if none).
    pub fn pick_building(&self, c: &mut CandidateLot) -> Outcome {
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::BuildStart);
        let outcome = self.choose_building(c);
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::Picked { candidate: c, outcome: outcome.0 });
        outcome
    }

    /// The pick of [`Self::pick_building`].
    fn choose_building(&self, c: &mut CandidateLot) -> Outcome {
        self.find_existing_capacity(c);
        let dev = self.developer();
        let purpose = dev.get_purpose();
        let ld = ctx()
            .building_development_sim()
            .get_lot_developer()
            .expect("GetLotDeveloper null (the original does not test)");
        let mut style: u32 = 0x3000;
        if !ld.needs_anchor_building(&c.rect, BuildingOccupant_PurposeType(purpose.cast_unsigned())) {
            let map = dev.get_style_percentages();
            style = 0;
            if !map.is_empty() {
                let mut r = with_s_random(|g| g.random_uint32_uniform(100));
                for (k, p) in &map {
                    let v = (p.0 * 100.0f32 + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000);
                    if r < v {
                        style = *k;
                        break;
                    }
                    r = r.wrapping_sub(v);
                }
            }
        }
        let cfgs: Vec<Rc<dyn LotConfigurationInterface>> =
            self.configurations.borrow().iter().map(|x| x.0.clone()).collect();
        let mut picked: BTreeSet<ByCreation<Rc<dyn LotConfigurationInterface>>> = BTreeSet::new();
        for cfg in cfgs {
            if style != 0 && !cfg.is_compatible_with_style(style) {
                self.count_outcome(10, 9);
                continue;
            }
            let p4 = c.road_required != 0;
            if self.is_lot_configuration_compatible(&*cfg, c, p4).0 == 27 {
                picked.insert(configuration_key(cfg));
            }
        }
        if picked.is_empty() {
            return TractDeveloper_Outcome(0);
        }
        let mut r = with_s_random(|g| g.random_uint32_uniform(picked.len().trunc::<u32>()));
        *self.picked_configuration.borrow_mut() = None;
        let mut chosen = None;
        for p in &picked {
            if r == 0 {
                chosen = Some(p.0.clone());
                break;
            }
            r = r.wrapping_sub(1);
        }
        let chosen = chosen.expect("the draw is below the set's size");
        *self.picked_configuration.borrow_mut() = Some(chosen.clone());
        let f38 = c.capacity;
        let lo = if self.is_retry_lap() != 0 || c.kind == 4 {
            let mut a = if self.is_retry_lap() != 0 {
                f38.wrapping_add(1)
            } else {
                self.demand_target()
                    .wrapping_sub(self.built_capacity())
                    .wrapping_add(f38)
                    .wrapping_add(self.subdivision_capacity())
            };
            if a < f38 {
                a = f38;
            }
            if c.kind == 4 {
                a /= i32::from(c.subdivision_count);
            }
            a
        } else {
            let a = self.demand_target().wrapping_sub(self.built_capacity()).wrapping_add(f38);
            if a < f38 { f38 } else { a }
        };
        let hi = self.demand_limit().wrapping_sub(self.built_capacity()).wrapping_add(f38);
        let hi = if hi > lo { hi } else { lo.wrapping_add(1) };
        self.set_min_building_capacity(lo);
        self.set_max_building_capacity(hi);
        let obj = chosen
            .get_primary_building_configuration_object()
            .expect("configuration without a primary building object (the original does not test)");
        let bds = self.bds();
        let mut compatible: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
        let mut monopoly: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
        let mut last = 0i32;
        let ask_mods = mods_want(Hook::GrowthCandidate);
        for fam in object_families(&obj) {
            let mut types: framework::libcxx::UnorderedSet<u32> = framework::libcxx::UnorderedSet::new();
            bds.get_building_types_by_family(&mut types, fam);
            let order: Vec<u32> = types.iter().copied().collect();
            for t in order {
                if style != 0 {
                    let mut key = zero_key();
                    bds.get_building_key_from_type(t, &mut key);
                    if !::av_lib::occupant::Occupant::is_occupant_group_of_key(&key, style) {
                        self.count_outcome(10, 9);
                        continue;
                    }
                }
                let mut o = self.is_building_compatible(t).0;
                let eligible = o == 27 || (o == 2 && dev.get_monopoly_use() == 1);
                if ask_mods && eligible && self.mods_veto(c, &*chosen, t) {
                    // A veto reads as a blocked redevelopment.
                    self.count_outcome(12, 12);
                    o = 12;
                }
                last = o;
                if o == 2 {
                    if dev.get_monopoly_use() == 1 {
                        monopoly.insert(t);
                    }
                } else if o == 27 {
                    compatible.insert(t);
                }
            }
        }
        let pool: Vec<u32> = if !compatible.is_empty() {
            compatible.iter().copied().collect()
        } else if !monopoly.is_empty() {
            let mut copy: framework::libcxx::UnorderedMultiSet<u32> = framework::libcxx::UnorderedMultiSet::new();
            for t in monopoly.iter() {
                copy.insert(*t);
            }
            copy.iter().copied().collect()
        } else {
            return TractDeveloper_Outcome(last);
        };
        let r = with_s_random(|g| g.random_uint32_uniform(pool.len().trunc::<u32>()));
        self.picked_building_type.set(0);
        if let Some(t) = pool.get(r as usize) {
            self.picked_building_type.set((*t).cast_signed());
        }
        TractDeveloper_Outcome(27)
    }

    /// Splits the candidate lot along its facing. Reads the lot's size (unused), then the start cell and step by facing (0 west, 1, 2, 3; an unknown facing steps by 0 and leaves the new lot size at 0, which is a divergence from the reference). Removes the lot from the outcome map, demolishes it through the demolition service, reduces the pending count by the candidate's factor, and deletes the lot. Sets the target to max(1, factor + upper bound - current count) and resets the built count.
    /// Then, for the factor's number of steps: creates a lot if possible. While the count is below the target, the new lot gets a building (the first one picked, the others picked anew with outcome 27) whose capacity the construction-resource claim accepts. Construction starts, and the count and built count grow.
    pub fn perform_subdivision(&self, c: &mut CandidateLot) {
        let lot = c.lot.clone().expect("CandidateLot without a lot (the original does not test)");
        let (mut gx, mut gz) = (0u8, 0u8);
        lot.get_size(&mut gx, &mut gz);
        let (mut x, mut z) = (c.x, c.z);
        let (sx, sz) = (i32::from(c.size_x), i32::from(c.size_z));
        let (mut dx, mut dz, mut w, mut d) = (0i32, 0i32, 0i32, 0i32);
        match c.facing.cast_unsigned() {
            0 => {
                dx = -sx;
                x = x.wrapping_add(1).wrapping_sub(sx);
                w = sx;
                d = sz;
            }
            1 => {
                dz = -sx;
                x = x.wrapping_add(1).wrapping_sub(sz);
                w = sz;
                z = z.wrapping_add(1).wrapping_sub(sx);
                d = sx;
            }
            2 => {
                z = z.wrapping_add(1).wrapping_sub(sz);
                d = sz;
                dx = sx;
                w = sx;
            }
            3 => {
                w = sz;
                dz = sx;
                d = sx;
            }
            _ => {}
        }
        self.lot_outcomes.borrow_mut().remove(&ByAddress(lot.clone()));
        let list = vec![lot.clone()];
        ctx().demolition().demolish_lots(true, &list, Demolition_PrivilegeType(0), 0x800, false, None, None, None);
        self.set_built_capacity(self.built_capacity().wrapping_sub(c.capacity));
        self.lots().delete_lot(Some(&lot));
        let mut target = c.capacity.wrapping_add(self.demand_limit().wrapping_sub(self.built_capacity()));
        if target == 0 {
            target = 1;
        }
        self.set_subdivision_capacity(0);
        if c.subdivision_count != 0 {
            let bds = self.bds();
            let mut i = 0i32;
            loop {
                let mut out: Option<Rc<dyn LotInterface>> = None;
                self.lots().create_lot_if_possible(x, z, w, d, c.facing, &mut out, false, false, None);
                if let Some(new_lot) = out
                    && self.built_capacity() < target
                {
                    let ok = i == 0 || self.pick_building(c).0 == 27;
                    let profile = bds.get_building_profile(self.picked_building_type.get().cast_unsigned());
                    if ok {
                        let cap = profile.word_8.trunc::<u16>();
                        if bds.claim_construction_resources(cap) {
                            let cfg = self.picked_configuration.borrow().clone();
                            self.ld().start_construction(
                                Some(&new_lot),
                                cfg.as_ref(),
                                self.picked_building_type.get().cast_unsigned(),
                                true,
                            );
                            notify_lot_developed(&new_lot, cfg.as_ref());
                            self.set_built_capacity(self.built_capacity().wrapping_add(i32::from(cap)));
                            self.set_subdivision_capacity(self.subdivision_capacity().wrapping_add(i32::from(cap)));
                        }
                    }
                }
                x = x.wrapping_add(dx);
                z = z.wrapping_add(dz);
                i += 1;
                if i >= i32::from(c.subdivision_count) {
                    break;
                }
            }
        }
    }

    /// Tries to build on the candidate lot. First claims the capacity of the building type picked by `PickBuilding`; if the claim fails, the failure is counted in the statistics table and the outcome is 20.
    /// Kind 2 demolishes the lot and reduces the running population total by its capacity. Kind 3 runs aggregation. Kind 4 releases the claimed capacity and runs subdivision, with outcome 27.
    /// With no lot, the no-lot counter is incremented and the outcome is 0. Otherwise construction starts on the lot, the capacity is added to the running total, and the outcome is 27.
    pub fn build(&self, c: &mut CandidateLot) -> Outcome {
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::BuildStart);
        let outcome = self.build_on(c);
        let event = crate::sim_trace::GrowthEvent::Built { candidate: c, outcome: outcome.0, farm: false };
        crate::sim_trace::growth(self, &event);
        outcome
    }

    /// The construction of [`Self::build`].
    fn build_on(&self, c: &mut CandidateLot) -> Outcome {
        let mut out: Option<Rc<dyn LotInterface>> = None;
        let r = self.pick_building(c);
        if r.0 != 27 {
            return r;
        }
        let bds = self.bds();
        let cap = bds.get_building_profile(self.picked_building_type.get().cast_unsigned()).word_8.trunc::<u16>();
        if !bds.claim_construction_resources(cap) {
            self.count_outcome(6, 20);
            return TractDeveloper_Outcome(20);
        }
        match c.kind {
            2 => {
                let lot = c.lot.clone();
                out = lot.clone();
                if let Some(l) = &lot {
                    self.lot_outcomes.borrow_mut().remove(&ByAddress(l.clone()));
                }
                let list: Vec<Rc<dyn LotInterface>> = lot.into_iter().collect();
                ctx().demolition().demolish_lots(
                    true,
                    &list,
                    Demolition_PrivilegeType(0),
                    0x800,
                    false,
                    None,
                    None,
                    None,
                );
                self.set_built_capacity(self.built_capacity().wrapping_sub(c.capacity));
            }
            3 => {
                out = self.perform_aggregation(c);
            }
            4 => {
                bds.release_construction_resources(cap);
                self.perform_subdivision(c);
                return TractDeveloper_Outcome(27);
            }
            _ => {}
        }
        let Some(lot) = out else {
            self.count_outcome(6, 0);
            return TractDeveloper_Outcome(0);
        };
        let cfg = self.picked_configuration.borrow().clone();
        self.ld().start_construction(Some(&lot), cfg.as_ref(), self.picked_building_type.get().cast_unsigned(), true);
        notify_lot_developed(&lot, cfg.as_ref());
        self.set_built_capacity(self.built_capacity().wrapping_add(i32::from(cap)));
        TractDeveloper_Outcome(27)
    }

    /// Builds a farm: a group of lots around the candidate rectangle that do not overlap it, are suitable, and are not already taken. The group grows as each accepted lot adds its own surrounding lots.
    /// Fewer than 15 farm lots gives outcome 0. Otherwise it claims resources for the lot count plus 30 (failing with 0), releases 30, and calls `Build`.
    /// On outcome 27, one of the building's lot configurations is chosen at random (0 without an exemplar or property). Its capacity is read from the building profile. With a configuration, every farm lot gets the facing, construction starts, the lot leaves the candidate pool, its state is set to 3, and its population is set to 0x4100 with that capacity. Without one, the claimed resources are released. The outcome is 27. Other outcomes from `Build` release the resources and are returned.
    pub fn build_farm(&self, c: &mut CandidateLot) -> Outcome {
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::BuildStart);
        let outcome = self.build_farm_on(c);
        let event = crate::sim_trace::GrowthEvent::Built { candidate: c, outcome: outcome.0, farm: true };
        crate::sim_trace::growth(self, &event);
        outcome
    }

    /// The construction of [`Self::build_farm`].
    fn build_farm_on(&self, c: &mut CandidateLot) -> Outcome {
        let mut farm: Vec<Rc<dyn LotInterface>> = Vec::new();
        let mut around: Vec<Rc<dyn LotInterface>> = Vec::new();
        let lm = self.lots();
        for dir in [1, 2, 4, 8] {
            lm.get_lots_surrounding_rect(&c.rect, &mut around, dir);
        }
        let mut k = 0;
        while k < around.len() {
            let lot = around[k].clone();
            k += 1;
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            if r.x2 < c.rect.x1 || r.x1 > c.rect.x2 || r.y2 < c.rect.y1 || r.y1 > c.rect.y2 {
                let o = self.is_lot_suitable(&lot, true).0;
                if o == 21 || o == 27 {
                    let a = Rc::as_ptr(&lot).cast::<()>();
                    if !farm.iter().any(|f| Rc::as_ptr(f).cast::<()>() == a) {
                        farm.push(lot.clone());
                        for dir in [1, 2, 4, 8] {
                            lm.get_lots_surrounding_lot(Some(&lot), &mut around, dir);
                        }
                    }
                }
            }
        }
        let n = farm.len().trunc::<i32>();
        if n < 15 {
            return TractDeveloper_Outcome(0);
        }
        let bds = self.bds();
        if !bds.claim_construction_resources(n.wrapping_add(30).trunc::<u16>()) {
            return TractDeveloper_Outcome(0);
        }
        bds.release_construction_resources(30);
        let r = self.build(c);
        if r.0 != 27 {
            bds.release_construction_resources(n.trunc::<u16>());
            return r;
        }
        let mut key = zero_key();
        bds.get_building_key_from_type(self.picked_building_type.get().cast_unsigned(), &mut key);
        let mut id = 0u32;
        let ex = rm_exemplar(&key);
        if let Some(ex) = &ex {
            let h = ex.as_isc_property_holder().expect("exemplar without property holder (the original does not test)");
            if let Some(p) = h.get_property(PROP_FARM_LOT_CONFIGURATIONS) {
                let v = p.get_property_value();
                let arr = v.uint32_values();
                let count = v.get_count();
                let i = with_s_random(|g| g.random_uint32_uniform(count));
                // The draw is below the count, so the index is in range.
                id = arr.get(i as usize).copied().unwrap_or_default();
            }
        }
        let cap = bds.get_building_profile(id).word_8.trunc::<u16>();
        let cfg = self
            .lot_configuration_manager
            .borrow()
            .clone()
            .expect("+0x40 null (the original does not test)")
            .get_lot_configuration(id);
        match cfg {
            None => bds.release_construction_resources(n.trunc::<u16>()),
            Some(cfg) => {
                for lot in &farm {
                    lot.set_facing(c.facing);
                    self.ld().start_construction(Some(lot), Some(&cfg), id, false);
                    self.lot_outcomes.borrow_mut().remove(&ByAddress(lot.clone()));
                    lot.set_state(Lot_HabitationState(3), BuildingOccupant_WealthType(0), Lot_VacateReason(0));
                    lot.set_population(BuildingDevelopmentSimulator_DeveloperType(0x4100), cap);
                    notify_lot_developed(lot, Some(&cfg));
                }
            }
        }
        drop(ex);
        TractDeveloper_Outcome(27)
    }
}

/// Custom property: the building's styles, as an array of style ids.
const PROP_BUILDING_STYLES: u32 = 0xaa1d_d400;
/// Custom property: whether the building is wall-to-wall. It overrides the occupant groups.
const PROP_BUILDING_IS_WALL_TO_WALL: u32 = 0xaa1d_d401;
/// The occupant groups the community uses for wall-to-wall buildings.
const WALL_TO_WALL_GROUPS: [u32; 6] = [0xd02c_802e, 0xb5c0_0a05, 0xb5c0_0b05, 0xb5c0_0dde, 0xb5c0_0f0a, 0xb5c0_0f0b];
/// The occupant groups that name the game's building styles.
const STYLE_GROUPS: std::ops::Range<u32> = 0x2000..0x3000;

/// Whether a running mod listens to `hook`; with no mod loaded this is one flag test.
pub(crate) fn mods_want(hook: Hook) -> bool {
    av_mods::site::active() && av_mods::site::with_mods(|mods| mods.wants(hook)) == Some(true)
}

/// A building exemplar's styles and wall-to-wall flag, as `GrowthCandidate` reports them.
fn building_traits(key: &PersistResourceKey) -> (Vec<u32>, bool) {
    let mut groups = Vec::new();
    ::av_lib::occupant::Occupant::get_occupant_groups_of_key(key, &mut groups);
    let mut styles = None;
    let mut flag = None;
    if let Some(h) = rm_exemplar(key).and_then(|ex| ex.as_isc_property_holder()) {
        styles = h.get_property(PROP_BUILDING_STYLES).map(|p| p.get_property_value().uint32_values().to_vec());
        if h.get_property(PROP_BUILDING_IS_WALL_TO_WALL).is_some() {
            let mut value = false;
            prop_bool(&*h, PROP_BUILDING_IS_WALL_TO_WALL, &mut value);
            flag = Some(value);
        }
    }
    styles_and_wall_to_wall(&groups, styles, flag)
}

/// The exemplar's own style list and flag win over what its occupant groups say.
fn styles_and_wall_to_wall(groups: &[u32], styles: Option<Vec<u32>>, flag: Option<bool>) -> (Vec<u32>, bool) {
    let styles = styles.unwrap_or_else(|| groups.iter().copied().filter(|g| STYLE_GROUPS.contains(g)).collect());
    (styles, flag.unwrap_or_else(|| groups.iter().any(|g| WALL_TO_WALL_GROUPS.contains(g))))
}

fn cell_rect(r: &GridRect<i32>) -> CellRect {
    CellRect { x0: r.x1, z0: r.y1, x1: r.x2, z1: r.y2 }
}

fn lot_ref(lot: &dyn LotInterface) -> ObjRef {
    ObjRef::from_raw(lot.creation_serial())
}

/// `LotDeveloped`, once construction was started on a lot.
fn notify_lot_developed(lot: &Rc<dyn LotInterface>, cfg: Option<&Rc<dyn LotConfigurationInterface>>) {
    if !mods_want(Hook::LotDeveloped) {
        return;
    }
    let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
    lot.get_bounding_rect(&mut rect);
    let zone = usize::try_from(lot.get_zone_type()).ok().and_then(|i| ZoneKind::ALL.get(i).copied());
    let mut event = LotEvent {
        lot: lot_ref(&**lot),
        rect: cell_rect(&rect),
        zone: zone.unwrap_or_default(),
        lot_config: LotConfigId(cfg.map_or(0, |c| c.get_id().cast_unsigned())),
    };
    av_mods::site::with_session(|mods, world, out| mods.lot_developed(world, &mut event, out));
}

impl TractDeveloper {
    /// Asks the mods about one building the candidate could get (`GrowthCandidate`); true when one cancels it.
    fn mods_veto(&self, c: &CandidateLot, cfg: &dyn LotConfigurationInterface, building_type: u32) -> bool {
        let bds = self.bds();
        let mut key = zero_key();
        bds.get_building_key_from_type(building_type, &mut key);
        let (styles, wall_to_wall) = building_traits(&key);
        let mut event = GrowthCandidateEvent {
            tract: cell_rect(&c.rect),
            lot: c.lot.as_deref().map(lot_ref),
            // The candidate's mask has bit `w` for wealth `w`; the event's has bit `w - 1`.
            occupied_wealth_mask: (c.occupied_wealth_mask >> 1).to_le_bytes()[0],
            current_stage: u8::try_from(c.max_growth_stage).unwrap_or(0),
            candidate: Candidate {
                building: Tgi { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id },
                lot_config: LotConfigId(cfg.get_id().cast_unsigned()),
                wealth: u8::try_from(bds.get_building_profile(building_type).wealth).unwrap_or(0),
                stage: u8::try_from(cfg.get_growth_stage()).unwrap_or(0),
                styles,
                wall_to_wall,
            },
        };
        av_mods::site::with_session(|mods, world, out| mods.growth_candidate(world, &mut event, out))
            == Some(Flow::Cancel)
    }
}

/// Tells the mods that a city save is under way: `CitySaveBegin` when made, `CitySaveEnd` when dropped, so every way
/// out of the save ends it. It lives here because the city crate reaches the mod host through this one.
#[must_use = "the save ends for the mods when this is dropped"]
pub struct CitySaveNotice(());

impl CitySaveNotice {
    pub fn begin() -> CitySaveNotice {
        if av_mods::site::active() {
            av_mods::site::with_session(|mods, world, out| mods.notify_city_save_begin(world, out));
        }
        CitySaveNotice(())
    }
}

impl Drop for CitySaveNotice {
    fn drop(&mut self) {
        if av_mods::site::active() {
            av_mods::site::with_session(|mods, world, out| mods.notify_city_save_end(world, out));
        }
    }
}

impl Drop for TractDeveloper {
    fn drop(&mut self) {}
}

impl Object for TractDeveloper {
    // Answers queries for the developer's interface IDs (0xe4fda3d4, 0x452294aa, 1, and 0xa818ed1b, which returns this object) and adds a reference to the object.
    // Adding a reference increments the count. Releasing decrements it while the count is above 1. When the last reference is dropped, the developer shuts down and is freed.
    framework::interfaces! { TractDeveloper [ref_count signed => TractDeveloper::shutdown_impl] {
        dyn TractDeveloperInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        struct TractDeveloper,
    } }
}

/// An IID for the concrete tract developer face (see its interface lookup), which exists only in
/// Avenue and not in the original binary. Code that reads the class's own state asks for it by
/// `query`; the original holds the concrete pointer instead.
pub const IID_PORT_TRACT_DEVELOPER: u32 = 0xffff_0d46;
impl framework::object::InterfaceId for TractDeveloper {
    const IID: u32 = IID_PORT_TRACT_DEVELOPER;
}
framework::role_slot!(TractDeveloper);

impl TractDeveloper {
    /// Runs one growth cycle for a tract. It copies the profile's developer, tract, construction info, capacity, and demand values, zeroes the per-cycle counters, and sets up the output list.
    /// It records the attempt with the sim date, developer, tract, population, capacity, desirability, and free construction resources.
    /// It then loops up to the tract size squared plus one times. Each pass clears the candidate state and lists existing lots, taking over abandoned ones if possible. If no lot configurations are possible, the pass moves on. Otherwise it gathers candidates from existing, aggregation, and (for purposes other than 5) subdivision lots, keeping the highest outcome.
    /// With no candidates, the outcome (27 becomes 3) is added to the list and recorded. With candidates, they are scored and sorted, then each is built, using `BuildFarm` for purpose 5. Each result is added to the list and recorded.
    /// Outcome 20 ends the cycle, as does the population reaching the desired total. Outcome 27 ends it only for purposes below 5. A further pass happens only if nothing ended the cycle and, after the first pass, the outcome was 27.
    /// Finally it records the growth attempt, writes the final flag to the caller, and returns the running total.
    pub fn grow_impl(&self, profile: &GrowthProfile, outcomes: &mut Vec<Outcome>, any_built: &mut bool) -> i32 {
        let dev = profile.developer.clone().expect("GrowthProfile without a developer (the original crashes)");
        let (x, z) = (profile.value_8, profile.density_type);
        let purpose = dev.get_purpose();
        *self.growth_developer.borrow_mut() = Some(dev.clone());
        self.set_tract_x(x);
        self.set_tract_z(z);
        self.set_profile_stage(i32::from(profile.min_level));
        // `GetConstructionInfo` writes over `construction_info`: what it does not write stays as it
        // was.
        let [c0, c1, c2, c3] = self.construction_info.get();
        let mut cp = BuildingDevelopmentSimulator_ConstructionProfile {
            zone_category: c0.cast_unsigned(),
            developer_f70: c1.cast_unsigned(),
            wealth: c2.cast_unsigned(),
            purpose: c3.cast_unsigned(),
            ..Default::default()
        };
        dev.get_construction_info(&mut cp);
        self.construction_info.set([
            cp.zone_category.cast_signed(),
            cp.developer_f70.cast_signed(),
            cp.wealth.cast_signed(),
            cp.purpose.cast_signed(),
        ]);
        let capacity = dev.get_capacity_map().expect("GetCapacityMap null (the original crashes)");
        self.set_tract_capacity(i32::from(capacity.get_tract_value(x, z)));
        let demand = dev.get_source_demand().expect("GetSourceDemand null (the original crashes)");
        let d = cvttss2si(demand.query_active_demand_value());
        let bridge_row = if d > 0 { d } else { 1 };
        self.set_demand_target(bridge_row);
        self.set_demand_limit(cvttss2si(bridge_row.to_f32_lossy() * self.growth_factor_78()));
        self.set_built_capacity(0);
        self.set_subdivision_capacity(0);
        *self.picked_configuration.borrow_mut() = None;
        // The address of the output list (nobody in the port reads it).
        self.set_outcome_list_addr(std::ptr::from_mut::<Vec<Outcome>>(outcomes) as usize as u64);
        self.set_non_abandoned_flag(0);
        let sim = ctx().simulator();
        self.set_sim_day(sim.get_sim_date().expect("GetSimDate null (the original crashes)").day_number());
        *self.recorded_developer.borrow_mut() = Some(dev.clone());
        self.set_recorded_tract([x, z]);
        let population = dev.get_population_map().expect("GetPopulationMap null (the original crashes)");
        let pop = i32::from(population.get_tract_value(x, z));
        let max_capacity = dev.get_max_capacity_map().expect("GetMaxCapacityMap null (the original crashes)");
        let max = i32::from(max_capacity.get_tract_value(x, z));
        let desirability = dev.get_desirability_map().expect("GetDesirabilityMap null (the original crashes)");
        let des = i32::from(desirability.get_tract_value(x, z));
        let bds = ctx().building_development_sim();
        let free = i32::from(bds.get_free_construction_resources().trunc::<u16>());
        self.set_recorded_stats([pop, 0, self.tract_capacity(), max, des, self.demand_target(), free]);
        self.build_attempts.borrow_mut().clear();
        {
            let mut f238 = self.outcome_counters_mut();
            f238.resize_with(13, Vec::new);
            for row in f238.iter_mut() {
                row.resize(28, 0);
                row.fill(0);
            }
        }
        let size = dev.get_desirability_map().expect("GetDesirabilityMap null (the original crashes)").get_tract_size();
        let mut budget = size.wrapping_mul(size).wrapping_add(1);
        let mut first = true;
        let mut done = false; // -0x38
        loop {
            self.existing_lots.borrow_mut().clear();
            self.configurations.borrow_mut().clear();
            Self::clear_candidate_list(&mut self.candidates.borrow_mut());
            self.set_is_retry_lap(u8::from(!first));
            self.picked_building_type.set(0);
            self.set_last_land_value(0);
            self.set_min_building_capacity(-1);
            self.set_max_building_capacity(-1);
            self.lot_outcomes.borrow_mut().clear();
            self.list_existing_lots();
            let taken = self.take_over_abandoned().0;
            let mut r = 0;
            if taken > 0 {
                r = taken;
                if taken == 27 {
                    outcomes.push(TractDeveloper_Outcome(27));
                    self.record_build_attempt();
                    break;
                }
            }
            let mut end = done; // cl
            'body: {
                if self.list_possible_lot_configurations().0 != 27 {
                    break 'body;
                }
                let e = self.list_candidate_lots_existing().0;
                if e >= r {
                    r = e;
                }
                let a = self.list_candidate_lots_aggregation().0;
                if a >= r {
                    r = a;
                }
                if purpose != 5 {
                    let s = self.list_candidate_lots_subdivision().0;
                    if s >= r {
                        r = s;
                    }
                }
                if self.candidates.borrow().is_empty() {
                    if r == 27 {
                        r = 3;
                    }
                    outcomes.push(TractDeveloper_Outcome(r));
                    {
                        let mut f238 = self.outcome_counters_mut();
                        let v = &mut f238[0][r.cast_unsigned() as usize];
                        *v = v.wrapping_add(1);
                    }
                    self.record_build_attempt();
                    break 'body;
                }
                self.score_candidate_lots();
                if self.candidates.borrow().is_empty() {
                    break 'body;
                }
                {
                    let mut cands = self.candidates.borrow_mut();
                    framework::libcxx::sort(&mut cands[..], |a, b| {
                        Self::compare_candidate_lots(&a.borrow(), &b.borrow())
                    });
                }
                let mut i = 0usize;
                loop {
                    let c = {
                        let cands = self.candidates.borrow();
                        match cands.get(i) {
                            Some(c) => c.clone(),
                            None => break,
                        }
                    };
                    r = if self.developer().get_purpose() == 5 {
                        self.build_farm(&mut c.borrow_mut()).0
                    } else {
                        self.build(&mut c.borrow_mut()).0
                    };
                    outcomes.push(TractDeveloper_Outcome(r));
                    self.record_build_attempt();
                    if r == 20 {
                        end = self.is_retry_lap() != 0;
                        break;
                    }
                    if self.built_capacity() >= self.demand_target() {
                        end = true;
                        break;
                    }
                    if r == 27 {
                        if (self.developer().get_purpose().wrapping_sub(5).cast_unsigned()) < 4 {
                            end = true;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            if budget <= 0 {
                break;
            }
            let next = if first || r == 27 { end } else { true };
            budget -= 1;
            first = false;
            if next {
                break;
            }
            done = next;
        }
        self.record_growth_attempt();
        *any_built = self.non_abandoned_flag() != 0;
        self.built_capacity()
    }
}

impl TractDeveloperInterface for TractDeveloper {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn grow(&self, growth_profile: &GrowthProfile, out_outcomes: &mut Vec<Outcome>, out_flag: &mut bool) -> i32 {
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::GrowBegin(growth_profile));
        let built = self.grow_impl(growth_profile, out_outcomes, out_flag);
        crate::sim_trace::growth(self, &crate::sim_trace::GrowthEvent::GrowEnd { built, any_built: *out_flag });
        built
    }
    fn decline(&self, growth_profile: &GrowthProfile) -> i32 {
        self.decline_impl(growth_profile)
    }
    fn update_population(&self, growth_profile: &GrowthProfile) {
        self.update_population_impl(growth_profile);
    }
    fn get_current_style(&self) -> i32 {
        self.get_current_style_impl()
    }
    /// Returns a copy of the active styles list.
    fn get_active_styles(&self) -> Vec<u32> {
        self.active_styles_ref().clone()
    }
    fn set_active_styles(&self, values: &[u32]) {
        self.set_active_styles_impl(values);
    }
    /// Returns true when the stored all-styles flag is zero.
    fn is_using_all_styles_at_once(&self) -> bool {
        self.one_style_at_a_time.get() == 0
    }
    /// Stores the inverse of the given flag as the all-styles setting.
    fn use_all_styles_at_once(&self, all_at_once: bool) {
        self.one_style_at_a_time.set(u8::from(all_at_once) ^ 1);
    }
    /// Returns the number of years between style changes.
    fn get_years_between_style_changes(&self) -> i32 {
        self.years_between_style_changes()
    }
    /// Sets the number of years between style changes.
    fn set_years_between_style_changes(&self, years_between_style_changes: i32) {
        self.set_years_between_style_changes(years_between_style_changes);
    }
}

impl Serializable for TractDeveloper {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        /// Returns the class ID of the tract developer.
        return CLSID_TRACT_DEVELOPER
    }
}

impl MessageTarget2Interface for TractDeveloper {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg.get_type())
    }
}

#[cfg(test)]
mod tests_driver;

#[cfg(test)]
mod tests_score_candidate_lots;

#[cfg(test)]
mod tests_building_styles;

#[cfg(test)]
mod tests_creation_order;
#[cfg(test)]
mod tests_lot_geometry;
#[cfg(test)]
mod tests_lot_suitability;

#[cfg(test)]
mod tests_pick_building;

/// No Kick Out: which existing buildings a new lot configuration may replace.
#[cfg(test)]
mod tests_no_kick_out {
    use super::*;
    use av_testkit::api::{
        FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeLotConfigurationInterface,
        FakeLotInterface, FakeZoneManagerInterface,
    };

    /// An existing lot of the given habitation state, whose building has wealth 1 and growth stage `stage`.
    struct Lot {
        state: u32,
        stage: i32,
    }
    impl Object for Lot {}
    impl FakeLotInterface for Lot {
        fn get_state(&self) -> Lot_HabitationState {
            Lot_HabitationState(self.state)
        }
        fn get_building_type(&self, _: bool) -> i32 {
            7
        }
        fn get_slope(&self) -> f32 {
            0.0
        }
        fn get_capacity_by_developer_type(&self, _: BuildingDevelopmentSimulator_DeveloperType, _: bool) -> i32 {
            10
        }
        fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
            Some(Rc::new(Config { stage: self.stage, wealth: 1 }))
        }
    }

    /// A 1x1 configuration of the given stage that takes only existing buildings of `wealth`.
    struct Config {
        stage: i32,
        wealth: i32,
    }
    impl Object for Config {}
    impl FakeLotConfigurationInterface for Config {
        fn get_size(&self, x: &mut u32, z: &mut u32) {
            (*x, *z) = (1, 1);
        }
        fn get_growth_stage(&self) -> i32 {
            self.stage
        }
        fn is_compatible_with_zone_type(&self, _: i32) -> bool {
            true
        }
        fn is_compatible_with_wealth_type(&self, wealth: i32) -> bool {
            wealth == self.wealth
        }
        fn get_minimum_slope(&self) -> f32 {
            0.0
        }
        fn get_maximum_slope(&self) -> f32 {
            1.0
        }
    }

    struct Developer;
    impl Object for Developer {}
    impl FakeGrowthDeveloperInterface for Developer {
        fn get_type(&self) -> i32 {
            3
        }
        fn get_sub_type(&self) -> i32 {
            0
        }
    }

    struct Zones;
    impl Object for Zones {}
    impl FakeZoneManagerInterface for Zones {
        fn get_zone_type(&self, _: i32, _: i32) -> i32 {
            1
        }
    }

    /// Every building has wealth 1; the caps are ignored.
    struct Buildings;
    impl Object for Buildings {}
    impl FakeBuildingDevelopmentSimulatorInterface for Buildings {
        fn cheat_ignore_caps(&self) -> bool {
            true
        }
        fn get_building_profile(&self, _: u32) -> Rc<BuildingOccupant_BuildingProfile> {
            Rc::new(BuildingOccupant_BuildingProfile { wealth: 1, ..Default::default() })
        }
    }

    /// The outcome of putting a configuration of `new_stage` and `new_wealth` on a lot in `state` whose building
    /// (wealth 1) is at stage 1. When `no_kick_out` is true, installs a mod decision handler at
    /// `DecisionSite::GrowthReplaceOccupied` that protects occupied buildings from wealth-mismatch replacement.
    fn outcome(state: u32, new_stage: i32, new_wealth: i32, no_kick_out: bool) -> i32 {
        let _mod = no_kick_out.then(|| {
            crate::extension::test_support::decider(
                crate::extension_parity_tests::test_rule_decider,
                crate::extension_parity_tests::RULE_TEST_SITES,
            )
        });
        let t = TractDeveloper::new();
        *t.growth_developer.borrow_mut() = Some(Rc::new(Developer));
        *t.zone_manager.borrow_mut() = Some(Rc::new(Zones));
        *t.building_development_sim.borrow_mut() = Some(Rc::new(Buildings));
        *t.outcome_counters_mut() = vec![vec![0; 32]; 12];
        let mut c = CandidateLot::new();
        c.kind = 1;
        c.lot = Some(Rc::new(Lot { state, stage: 1 }));
        c.size_x = 1;
        c.size_z = 1;
        let cfg = Config { stage: new_stage, wealth: new_wealth };
        t.is_lot_configuration_compatible(&cfg, &mut c, false).0
    }

    /// Behaviour: with the option off, a configuration of another wealth replaces an occupied building of the
    /// lower wealth. Why: port-only; the option is off by default and the original replaces it.
    #[test]
    fn off_a_higher_wealth_lot_replaces_an_occupied_building() {
        assert_eq!(outcome(1, 1, 2, false), 27);
    }

    /// Behaviour: with the option on, it does not. Why: port-only; the option protects the lower-wealth building.
    #[test]
    fn on_a_higher_wealth_lot_cannot_replace_an_occupied_building() {
        assert_eq!(outcome(1, 1, 2, true), 12);
        assert_eq!(outcome(3, 2, 2, true), 12, "state 3 is still occupied");
    }

    /// Behaviour: with the option on, a higher stage of the same wealth still upgrades an occupied building, and
    /// the same stage still does not. Why: port-only; the option keeps density upgrades.
    #[test]
    fn on_a_same_wealth_higher_stage_upgrades_an_occupied_building() {
        assert_eq!(outcome(1, 2, 1, true), 27);
        assert_eq!(outcome(1, 1, 1, true), 12);
    }

    /// Behaviour: with the option on, an abandoned lot (state 4) is redeveloped by any wealth. Why: port-only;
    /// nobody lives there to be kicked out.
    #[test]
    fn on_an_abandoned_lot_is_redeveloped_by_any_wealth() {
        assert_eq!(outcome(4, 1, 2, true), 27);
        assert_eq!(outcome(4, 1, 2, false), 27);
    }

    /// The replacement of occupied lots driven by a mod's decision handler at `GrowthReplaceOccupied`.
    mod extension_parity_tests {
        use super::*;
        use crate::extension::test_support;
        use crate::extension_parity_tests::{RULE_TEST_SITES, original_decider};

        fn outcomes(refuses_wealth_mismatch: bool) -> Vec<i32> {
            let mut out = Vec::new();
            for state in 0..=4 {
                for stage in 1..=2 {
                    for wealth in 1..=3 {
                        out.push(outcome(state, stage, wealth, refuses_wealth_mismatch));
                    }
                }
            }
            out
        }

        /// The outcomes with no handler (the original game).
        const ORIGINAL: [i32; 30] = [
            12, 27, 27, 27, 27, 27, 12, 27, 27, 27, 27, 27, 12, 27, 27, 27, 27, 27, 12, 27, 27, 27, 27, 27, 12, 27, 27,
            27, 27, 27,
        ];

        /// The outcomes with a handler refusing a configuration that drops an occupant's wealth.
        const REFUSING: [i32; 30] = [
            12, 12, 12, 27, 12, 12, 12, 12, 12, 27, 12, 12, 12, 12, 12, 27, 12, 12, 12, 12, 12, 27, 12, 12, 12, 27, 27,
            27, 27, 27,
        ];

        /// Behaviour: a handler refusing the replacement gives its pinned outcomes; with no handler, or one that
        /// leaves the answer, the outcomes are the original's. Why: only a subscribed mod protects occupants.
        #[test]
        fn no_kick_out_decision_matches_pinned_outcomes() {
            assert_eq!(outcomes(true), REFUSING);
            assert_eq!(outcomes(false), ORIGINAL, "no handler");
            let _leave = test_support::decider(original_decider, RULE_TEST_SITES);
            assert_eq!(outcomes(false), ORIGINAL, "a handler that leaves the answer");
        }
    }
}

/// One linked mod installed for the length of a test.
#[cfg(test)]
pub(crate) mod mod_test_support {
    use av_mods::{
        ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline, site,
    };
    use avenue_mod_api::{API, CellXZ, Date, Hooks, Money, NativeMod, ObjRef, ZoneType};

    struct NoWorld;

    impl WorldView for NoWorld {
        fn date(&self) -> Date {
            Date::default()
        }
        fn funds(&self) -> Money {
            Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (64, 64)
        }
        fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
            None
        }
        fn saved_id(&self, _object: ObjRef) -> Option<u64> {
            None
        }
    }

    thread_local! {
        static CREATE: std::cell::Cell<fn() -> Box<dyn Hooks>> = const { std::cell::Cell::new(|| unreachable!()) };
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || CREATE.get()() }
    }

    /// Runs `body` with the mod loaded; `capabilities` is the inside of the quoted manifest list.
    pub(crate) fn with_mod(create: fn() -> Box<dyn Hooks>, capabilities: &str, body: impl FnOnce()) {
        CREATE.set(create);
        let manifest = format!(
            "id = \"probe\"\nname = \"Probe\"\nversion = \"0.1.0\"\nauthors = [\"t\"]\ndescription = \"d\"\n\
             api = \"1.0\"\nkind = \"native\"\ncapabilities = [\"{capabilities}\"]\n[native]\nbuild = \"test\"\n"
        );
        let dir = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("Settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("probe").unwrap(), true);
        choices.set_trusted("probe@0.1.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { manifest: manifest.leak(), entry, locales: &[] }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert!(
            mods.problems().is_empty(),
            "{:?}",
            mods.problems().iter().map(ToString::to_string).collect::<Vec<_>>()
        );
        site::install(site::Session { mods, world: Box::new(NoWorld) });
        body();
        site::uninstall();
    }
}

#[cfg(test)]
mod tests_mod_hooks {
    use std::sync::Mutex;

    use av_testkit::api::{
        FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeLotConfigurationInterface,
        FakeLotDeveloperInterface, FakeZoneManagerInterface,
    };
    use avenue_mod_api::{Hooks, Registrar, SimHost};

    use super::mod_test_support::with_mod;
    use super::*;

    const TYPE: u32 = 0x77;

    struct Config;
    impl Object for Config {}
    impl FakeLotConfigurationInterface for Config {
        fn creation_serial(&self) -> u64 {
            1
        }
        fn get_id(&self) -> i32 {
            9
        }
        fn get_size(&self, x: &mut u32, z: &mut u32) {
            (*x, *z) = (2, 2);
        }
        fn is_compatible_with_zone_type(&self, _: i32) -> bool {
            true
        }
        fn is_compatible_with_wealth_type(&self, _: i32) -> bool {
            true
        }
        fn get_growth_stage(&self) -> i32 {
            3
        }
        fn get_minimum_slope(&self) -> f32 {
            0.0
        }
        fn get_maximum_slope(&self) -> f32 {
            100.0
        }
        fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
            Some(Rc::new(LotConfigObject { ids: vec![1], ..Default::default() }))
        }
    }

    struct Developer;
    impl Object for Developer {}
    impl FakeGrowthDeveloperInterface for Developer {
        fn get_type(&self) -> i32 {
            3
        }
        fn get_purpose(&self) -> i32 {
            2
        }
        fn get_wealth(&self) -> i32 {
            2
        }
        fn get_monopoly_use(&self) -> i32 {
            0
        }
        fn get_style_percentages(&self) -> BTreeMap<u32, Percentage> {
            BTreeMap::new()
        }
    }

    struct Zones;
    impl Object for Zones {}
    impl FakeZoneManagerInterface for Zones {
        fn get_zone_type(&self, _: i32, _: i32) -> i32 {
            1
        }
    }

    struct LotDeveloper;
    impl Object for LotDeveloper {}
    impl FakeLotDeveloperInterface for LotDeveloper {
        fn needs_anchor_building(&self, _: &GridRect<i32>, _: BuildingOccupant_PurposeType) -> bool {
            false
        }
        fn get_area_slope(&self, _: &GridRect<i32>, _: bool) -> f32 {
            0.0
        }
    }

    struct Buildings(Rc<LotDeveloper>);
    impl Object for Buildings {}
    impl FakeBuildingDevelopmentSimulatorInterface for Buildings {
        fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
            Some(self.0.clone())
        }
        fn cheat_ignore_caps(&self) -> bool {
            true
        }
        fn get_building_types_by_family(&self, out: &mut framework::libcxx::UnorderedSet<u32>, _: u32) -> u64 {
            out.insert(TYPE);
            1
        }
        fn get_building_key_from_type(&self, _: u32, key: &mut PersistResourceKey) -> bool {
            *key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: TYPE };
            true
        }
        fn get_building_profile(&self, _: u32) -> Rc<BuildingOccupant_BuildingProfile> {
            Rc::new(BuildingOccupant_BuildingProfile { purpose: 2, wealth: 2, word_8: 60, ..Default::default() })
        }
    }

    /// Picks a building for a candidate with an occupied wealth-1 building: (outcome, picked type).
    fn pick() -> (i32, i32) {
        let lot_developer = Rc::new(LotDeveloper);
        let bds: Rc<dyn BuildingDevelopmentSimulatorInterface> = Rc::new(Buildings(lot_developer.clone()));
        ctx().set_building_development_sim(Some(bds.clone()));
        ctx().set_rm(Some(av_iface::sl::FnResourceManager::get_resource(|_, _| None)));
        let t = TractDeveloper::new();
        *t.building_development_sim.borrow_mut() = Some(bds);
        *t.lot_developer.borrow_mut() = Some(lot_developer);
        *t.growth_developer.borrow_mut() = Some(Rc::new(Developer));
        *t.zone_manager.borrow_mut() = Some(Rc::new(Zones));
        let config: Rc<dyn LotConfigurationInterface> = Rc::new(Config);
        *t.configurations.borrow_mut() = [configuration_key(config)].into_iter().collect();
        t.set_demand_target(50);
        t.set_demand_limit(100);
        t.set_built_capacity(10);
        *t.outcome_counters_mut() = vec![vec![0; 28]; 13];
        let mut c = CandidateLot::new();
        (c.kind, c.size_x, c.size_z, c.capacity, c.state4_capacity) = (1, 2, 2, 0, 0);
        c.occupied_wealth_mask = 1 << 1;
        let outcome = t.pick_building(&mut c).0;
        let picked = t.picked_building_type.get();
        ctx().set_building_development_sim(None);
        ctx().set_rm(None);
        (outcome, picked)
    }

    static SEEN: Mutex<Vec<GrowthCandidateEvent>> = Mutex::new(Vec::new());

    struct Veto;
    impl Hooks for Veto {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::GrowthCandidate);
        }
        fn growth_candidate(&self, _host: &mut dyn SimHost, e: &mut GrowthCandidateEvent) -> Flow {
            SEEN.lock().unwrap().push(e.clone());
            Flow::Cancel
        }
    }

    #[test]
    fn a_growth_veto_blocks_the_candidate_and_no_subscriber_changes_nothing() {
        let plain = pick();
        assert_eq!(plain, (27, 0x77));
        with_mod(|| Box::new(Veto), "sim-write", || assert_eq!(pick(), (12, 0)));
        assert_eq!(pick(), plain);
        let seen = SEEN.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].candidate.building.instance_id, TYPE);
        assert_eq!((seen[0].candidate.lot_config.0, seen[0].candidate.wealth, seen[0].candidate.stage), (9, 2, 3));
    }

    #[test]
    fn exemplar_styles_and_flag_override_the_occupant_groups() {
        let groups = [0x1000, 0x2001, 0xb5c0_0a05];
        assert_eq!(styles_and_wall_to_wall(&groups, None, None), (vec![0x2001], true));
        assert_eq!(styles_and_wall_to_wall(&groups, Some(vec![7]), Some(false)), (vec![7], false));
    }

    static SAVES: Mutex<Vec<&str>> = Mutex::new(Vec::new());

    struct Watcher;
    impl Hooks for Watcher {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CitySaveBegin);
            r.subscribe(Hook::CitySaveEnd);
        }
        fn city_save_begin(&self, _host: &mut dyn SimHost) {
            SAVES.lock().unwrap().push("begin");
        }
        fn city_save_end(&self, _host: &mut dyn SimHost) {
            SAVES.lock().unwrap().push("end");
        }
    }

    #[test]
    fn the_save_notice_ends_on_an_early_return() {
        fn failing_save() -> Option<()> {
            let _mods = CitySaveNotice::begin();
            SAVES.lock().unwrap().push("capture");
            None
        }
        with_mod(|| Box::new(Watcher), "sim-read", || assert!(failing_save().is_none()));
        assert_eq!(*SAVES.lock().unwrap(), ["begin", "capture", "end"]);
    }
}

#[cfg(test)]
mod tests_corrupt_save;

#[cfg(test)]
mod tests_lot_developed;

#[cfg(test)]
mod tests_plain_state;
