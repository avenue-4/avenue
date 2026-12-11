//! Crime simulator state, in order: the simulator interfaces and message target, an init-done flag and a read-from-save flag, a refcount, the random iterator, references to the city, MS2, the occupant manager, the ordinance and police simulators, the crime grid and the occupants' crime-effect grid, two u32 values that are only serialized, the average crime, the list of crime events, the monthly crime count, the hotspot (x, z, value), the laws factor, the idle state, the criminal base, crimes of the month, the census (3 wealth levels x 4 education bands), economic factors, tract size, nine response curves, the decay, and the factor for non-jailed.
//! A null pointer is not dereferenced unchecked: the MS2 and fire-manager references only skip their call when absent. Anything that cannot continue without them (grid, demand, simulators) panics with the reason.
//! The census write at index `(int)(EQ / 50)` is unchecked, so outside 0..4 it lands in neighbouring fields. This port reproduces that overflow across the criminal base, crimes of the month, census, economic factors and tract size, and panics for indices outside that region.
//! The crime type table stores `CrimeType` by value, not as pointers that are deleted on clear.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::RandomSuper;

use crate::thread_state::THREAD_STATE;
use ::av_lib::load_save_help::RandomIterator;
use framework::cast::*;

/// Interface query for the message-target interface returns the message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Loading from a save asks for the grid serialization interface for both grids.
pub const IID_SIM_GRID_U8: u32 = 0xc9bd939a;
/// Reports the simulator type identifier to the framework.
pub const SIMULATOR_TYPE: u32 = 0x27567222;
/// Init assigns the instance ID to the crime grid and to the crime-effect grid.
pub const CRIME_GRID_ID: u32 = 0x89d5b895;
pub const CRIME_EFFECT_GRID_ID: u32 = 0x2a5ba1b3;
/// Messages are registered during Init and handled in `DoMessage`.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_ORDINANCE_CHANGED: u32 = <msg::OrdinanceOn as MessageId>::ID;
pub const MSG_RESOURCE_RELOADED: u32 = <msg::ExemplarChanged as MessageId>::ID;
/// `DoMessage` handles messages from the simulator, adding agents in phases 4, 6 and 10.
pub const MSG_SIM_0X6695681A: u32 = <msg::Idle as MessageId>::ID;
pub const MSG_SIM_0X66956814: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_SIM_0X66956816: u32 = <msg::GraphsView as MessageId>::ID;
/// Records a crime event when a crime occurs.
pub const MSG_CRIME_EVENT: u32 = <msg::CrimeEvent as MessageId>::ID;
/// Idle state 5: the crime month has ended.
pub const MSG_CRIME_MONTH_DONE: u32 = <msg::CrimeMonthDone as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::OccupantInserted, msg::OccupantRemoved, msg::OrdinanceOn, msg::ExemplarChanged];
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS_2: Subscriptions =
    subscriptions![msg::OrdinanceOn, msg::ExemplarChanged, msg::OccupantInserted, msg::OccupantRemoved];

/// Tunable values are read from the simulator tunables exemplar.
pub const EXEMPLAR_TYPE: u32 = 0x6534284a;
pub const TUNING_GROUP: u32 = 0xe7e2c2db;
pub const TUNING_INSTANCE: u32 = 0xc8e8f6c5;
/// Exemplar group holding the crime type definitions.
pub const CRIME_TYPE_GROUP: u32 = 0xea12f32c;
/// Property IDs of the simulator tunables.
pub const PROP_TRACT_SIZE: u32 = 0x47e2c200;
pub const PROP_CURVE_128: u32 = 0x49a34301;
pub const PROP_DECAY: u32 = 0x8a0cbaac;
pub const PROP_UNJAILED_FACTOR: u32 = 0x8a0cbaad;
pub const PROP_EQ_CURVES: u32 = 0x8a0cbaa4;
pub const PROP_ECONOMIC_CURVES: u32 = 0x8a0cbaa7;
pub const PROP_CRIMINAL_CURVE: u32 = 0x8a0cbaaa;
pub const PROP_POLICE_CURVE: u32 = 0x8a0cbaab;
/// Property IDs of a crime type exemplar.
pub const PROP_CRIME_NAME_STRING: u32 = 0x8a416b2e;
pub const PROP_CRIME_NAME: u32 = 0xaa12fcb0;
pub const PROP_CRIME_KEY: u32 = 0xaa12fcb1;
pub const PROP_CRIME_ZONE_FILTER: u32 = 0xaa12fcb2;
pub const PROP_CRIME_F34_FILTER: u32 = 0xaa12fcb3;
pub const PROP_CRIME_F38_FILTER: u32 = 0xaa12fcb4;
pub const PROP_CRIME_AMOUNT: u32 = 0xaa12fcb5;
pub const PROP_CRIME_STARTS_FIRE: u32 = 0xaa12fcb6;
pub const PROP_CRIME_CONDITION_FILTER: u32 = 0xaa12fcb7;
pub const PROP_CRIME_WEIGHT: u32 = 0xaa12fcb8;
/// Occupant-changed handler: reads the occupant's crime-effect property, a u8 value and a u8 radius.
pub const PROP_CRIME_EFFECT: u32 = 0xca5b9306;
/// Occupants carrying this property are kept out of the crime-effect grid.
pub const PROP_NO_CRIME_EFFECT: u32 = 0x029244db;
/// Message handling asks the ordinance simulator for its cumulative crime factor.
pub const ORDINANCE_CRIME_FACTOR: u32 = 0x28ed0380;
/// Adding a crime event fetches the disaster manager from the disaster layer (slot 7).
pub const DISASTER_FIRE: u32 = 0x621cda33;

/// Demand factor table used by `CalculateEconomicFactors`: three rows of six u32, zero-filled at the end.
pub const DEMAND_FACTORS: [[u32; 6]; 3] =
    [[0x4100, 0x4200, 0x4300, 0x3110, 0x3120, 0], [0x4400, 0x3320, 0x3130, 0, 0, 0], [0x3330, 0, 0, 0, 0, 0]];
/// Bits per zone 1..9 for the lot bits lookup.
pub const ZONE_BITS: [u32; 9] = [1, 1, 1, 2, 2, 2, 4, 4, 4];
/// Bits per lot condition 0..6 for the lot bits lookup.
pub const CONDITION_BITS: [u32; 7] = [1, 1, 2, 2, 4, 2, 2];

thread_local! {
    /// Whether the static state has been initialised.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    /// Shared random generator. It is seeded by the global initialiser, or by `seed_random`.
    /// One per thread, like the crime type table: the simulation runs on the game thread, and
    /// each unit test thread seeds and draws its own (B0612).
    static RANDOM: RefCell<Option<RandomSuper>> = const { RefCell::new(None) };
}

/// `RandomSuper sRandom(seed)`.
pub fn seed_random(seed: u32) {
    RANDOM.with(|r| *r.borrow_mut() = Some(RandomSuper::new(seed).game_static()));
}

fn with_random<R>(f: impl FnOnce(&mut RandomSuper) -> R) -> R {
    // Without [`global_init`], the seed of __GLOBAL__sub_I is taken on first use (like the LazyLock of the
    // other files).
    RANDOM.with(|r| f(r.borrow_mut().get_or_insert_with(|| RandomSuper::new(time_seed()).game_static())))
}

/// Salt `XORed` into the random seed.
pub const CRIME_RANDOM_SALT: u32 = 0x6c09_c3f6;

/// Seed of the file's program-start generator at the local time `now`: seconds counted from Julian day 0, `XORed` with the salt.
fn seed_at(now: framework::class_registry::LocalTime) -> u32 {
    ::av_lib::lot_base_texture_occupant::static_random_seed(now, CRIME_RANDOM_SALT)
}

/// [`seed_at`] the current local time.
fn time_seed() -> u32 {
    seed_at(::av_lib::lot_base_texture_occupant::local_now())
}

/// Global initialiser. The header constants (percentages, zero and one, luminance and colour values)
/// are kept once where their types live, not copied here. The crime type table starts empty and is
/// cleared at exit, and the random generator is seeded from `time_seed`.
/// Unlike the original game, it runs when the game calls it (or the random generator seeds itself on
/// first use), not when the image loads.
pub fn global_init() {
    THREAD_STATE.with(|tls| tls.crime_types.borrow_mut().clear());
    seed_random(time_seed());
}

/// A copy of `crime_types`, for the tests and for the other half of the class.
pub fn crime_types() -> Vec<CrimeType> {
    THREAD_STATE.with(|tls| tls.crime_types.borrow().clone())
}

/// Replaces `crime_types` (the tests build the table without the resource manager).
pub fn set_crime_types(types: Vec<CrimeType>) {
    THREAD_STATE.with(|tls| *tls.crime_types.borrow_mut() = types);
}

/// Reports whether the static state has been initialised.
pub fn static_initialized() -> bool {
    STATIC_INITIALIZED.with(std::cell::Cell::get)
}

/// The filter bits of a lot used to match crime types.
#[derive(Clone, Copy, Debug)]
pub struct LotBits {
    /// Bit of the lot's zone type.
    pub zone: u32,
    /// Bit of the building's second profile field.
    pub building_34: u32,
    /// Bit of the building's first profile field.
    pub building_38: u32,
    /// Bit of the lot's condition.
    pub condition: u32,
}

/// Crime type definition loaded from an exemplar.
pub struct CrimeType {
    /// Instance of the exemplar.
    pub id: u32,
    /// A string.
    pub name: EngineString,
    /// Zeroed on creation.
    pub reserved_28: u64,
    /// Zone flags, as read from the lot's bit lookup (argument 3).
    pub zone_bits: u32,
    /// Building profile flags, as read from the lot's bit lookup (argument 4).
    pub building_bits_34: u32,
    /// Building profile flags, as read from the lot's bit lookup (argument 5).
    pub building_bits_38: u32,
    /// Bits describing the lot's condition, as read from the lot's bit lookup (argument 6).
    pub condition_bits: u32,
    /// A resource key.
    pub key: PersistResourceKey,
    /// How much the crime adds to the crime grid.
    pub amount: u8,
    /// The crime sets the building on fire.
    pub starts_fire: u8,
    /// The weight in the draw.
    pub weight: f32,
}

/// A recorded crime event.
pub struct CrimeEvent {
    /// A reference-counted pointer to the lot.
    pub lot: Option<Rc<dyn LotInterface>>,
    /// The id of the crime type.
    pub crime_type: u32,
    /// The name of the type (a string).
    pub name: EngineString,
    pub unknown_30: u64,
    /// The resource key of the type.
    pub key: PersistResourceKey,
    /// Visuals created.
    pub visuals_created: u8,
}

fn clone(s: &EngineString) -> EngineString {
    EngineString::from_str(s.as_str())
}

fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

impl Default for CrimeType {
    fn default() -> Self {
        Self {
            id: 0,
            name: EngineString::from_str(""),
            reserved_28: 0,
            zone_bits: 0,
            building_bits_34: 0,
            building_bits_38: 0,
            condition_bits: 0,
            key: zero_key(),
            amount: 0,
            starts_fire: 0,
            weight: 0.0,
        }
    }
}

impl Clone for CrimeType {
    fn clone(&self) -> Self {
        Self { name: clone(&self.name), key: self.key, ..*self }
    }
}

impl Default for CrimeEvent {
    fn default() -> Self {
        Self {
            lot: None,
            crime_type: 0,
            name: EngineString::from_str(""),
            unknown_30: 0,
            key: zero_key(),
            visuals_created: 0,
        }
    }
}

impl Clone for CrimeEvent {
    fn clone(&self) -> Self {
        Self {
            lot: self.lot.clone(),
            crime_type: self.crime_type,
            name: clone(&self.name),
            unknown_30: self.unknown_30,
            key: self.key,
            visuals_created: self.visuals_created,
        }
    }
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn exemplar_holder(key: &PersistResourceKey) -> Option<Rc<dyn PropertyHolderInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
    let exemplar = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())?;
    Some(exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder"))
}

fn prop_variant(h: &dyn PropertyHolderInterface, id: u32) -> Option<Rc<dyn VariantInterface>> {
    h.get_property(id).map(|p| p.get_property_value())
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, int&): `GetValSint32`.
fn get_property_i32(h: &dyn PropertyHolderInterface, id: u32, out: &mut i32) -> bool {
    prop_variant(h, id).is_some_and(|v| v.get_val_sint32(out) & 0xff != 0)
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, float&): `GetValFloat32`.
fn get_property_f32(h: &dyn PropertyHolderInterface, id: u32) -> Option<f32> {
    let mut out = 0f32;
    let v = prop_variant(h, id)?;
    (v.get_val_float32(&mut out) & 0xff != 0).then_some(out)
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, unsigned char&): `GetValUint8`.
fn get_property_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    prop_variant(h, id).is_some_and(|v| v.get_val_uint8(out) & 0xff != 0)
}

/// Reads a string property of the holder into the output. Returns whether it succeeded.
fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_string(h, id, out)
}

/// Reads a resource-key property of the holder into the output. Returns whether it succeeded.
fn get_property_key(h: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_key(h, id, out)
}

/// Reads a byte-array property of the holder into the output vector. Returns whether it succeeded.
fn get_property_u8s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint8_array(h, id, out)
}

/// Decays a crime grid: each nonzero cell becomes `(int)(value * decay)` in its low byte. Cells are independent, so large grids run on the thread pool with the same result.
fn decay_cells(data: &[Vec<Cell<u8>>], nx: i32, nz: i32, decay: f32) {
    let decayed = |c: u8| if c != 0 { cvttss2si(f32::from(c) * decay).trunc::<u8>() } else { c };
    if !::av_lib::map_utilities::map_grid_cells(data, nx, nz, |_, _, c| decayed(c)) {
        for x in 0..nx.max(0).wrap::<usize>() {
            for z in 0..nz.max(0).wrap::<usize>() {
                data[x][z].set(decayed(data[x][z].get()));
            }
        }
    }
}

/// Evaluates the response curve at x and returns the output value.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    c.get_output_value(x)
}

/// Adds a radius effect to the grid. The int arguments, in call order, are the tract counts along X and Z, then the tract.
#[allow(clippy::too_many_arguments)]
// The shared grid helper takes the vector itself.
#[allow(clippy::ptr_arg)]
fn add_radius_effect(d: &[Vec<std::cell::Cell<u8>>], w: i32, h: i32, x: i32, z: i32, r: f32, v: f32, f: f32) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_u8(d, w, h, x, z, r, v, f);
}

/// The two ints at the start of the building profile, which the lot-bits lookup reads.
fn building_profile_ints(p: &BuildingOccupant_BuildingProfile) -> (u32, u32) {
    (p.purpose, p.wealth)
}

fn pt(x: f32, y: f32) -> GridPoint<f32> {
    GridPoint { x, y }
}

/// Parses filter data into a bitmask. Empty input stores -1 and then 0. Each byte b sets bit b-1, with the shift count masked to 5 bits. A byte of 0 stores -1 and stops.
pub fn parse_filter_data(filter_bytes: &[u8], out: &mut u32) {
    if filter_bytes.is_empty() {
        *out = u32::MAX;
    }
    *out = 0;
    for &b in filter_bytes {
        if b == 0 {
            *out = u32::MAX;
            return;
        }
        *out |= 1u32.wrapping_shl(u32::from(b).wrapping_sub(1));
    }
}

/// Class ID of the crime simulator.
pub const CLSID_CRIME_SIMULATOR: u32 = 0x8990_c09a;
/// Returns the requester satisfaction ID.
pub const REQUESTER_SATISFACTION_ID: i32 = 0x49a1_e996;
/// The interface ID requested when looking up the nearest crime simulator. The automaton query returns the automaton interface.
pub const IID_AUTOMATON_QI: u32 = 0xa9b4_0f05;
/// Accepts an occupant only if its type matches the `OCCUPANT_TYPE_PROP` property check.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;
pub const PROP_CRIME_PROP_TYPE: u32 = 0x8aa8_64d5;
/// Accepts an occupant only if its type is `OCCUPANT_TYPE_SIM` and it is an occupant group.
pub const OCCUPANT_TYPE_SIM: u32 = 0x496e_5783;
pub const SIM_OCCUPANT_GROUP: u32 = 0x4102;
/// Returns the class identifier shared by both occupant filters.
pub const CLSID_OCCUPANT_FILTER: u32 = 0xa9c7_4dc9;

/// Shared base of the two occupant filters. It holds both interface tables and a reference count that starts at 0.
macro_rules! crime_filter_base {
    ($t:ident) => {
        pub struct $t {}

        impl $t {
            pub fn new() -> Rc<Self> {
                Rc::new(Self {})
            }
        }

        impl Object for $t {
            // Answers queries for the serializable, base and occupant-filter interfaces. Adding a reference succeeds and returns true. Reference counting is the framework default.
            framework::interfaces! { $t {
                dyn Serializable,
                dyn Object,
                dyn OccupantFilterInterface,
            } }
        }

        impl Serializable for $t {
            /// Writes a 16-bit version tag of 3. Returns true only if the stream reports no error.
            fn write(&self, s: &dyn OStream) -> bool {
                s.set_uint16(3);
                !s.get_error()
            }
            /// Reads a 16-bit version tag and accepts it only if it equals 3 and the stream has no error.
            fn read(&self, s: &dyn IStream) -> bool {
                let mut v = 0u16;
                s.get_uint16(&mut v);
                if v != 3 {
                    return false;
                }
                !s.get_error()
            }
            framework::gzclsid! {
                /// Returns the filter's class identifier.
                return CLSID_OCCUPANT_FILTER
            }
        }
    };
}

crime_filter_base!(CrimePropOccupantFilter);
crime_filter_base!(CrimeSimOccupantFilter);

impl Drop for CrimePropOccupantFilter {
    /// Drops the filter's reference-counted handle. No other cleanup is needed.
    fn drop(&mut self) {}
}

impl Drop for CrimeSimOccupantFilter {
    /// Drops the filter's reference-counted handle. No other cleanup is needed.
    fn drop(&mut self) {}
}

impl OccupantFilterInterface for CrimePropOccupantFilter {
    /// Includes an occupant only if its type is `OCCUPANT_TYPE_PROP` and its property holder has property `0x8aa864d5`. The occupant and holder are used without null checks.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("cISC4Occupant* null (the original dereferences it)");
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original dereferences it)");
        h.has_property(PROP_CRIME_PROP_TYPE)
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl OccupantFilterInterface for CrimeSimOccupantFilter {
    /// Includes an occupant only if its type is `OCCUPANT_TYPE_SIM` and it is an occupant group (group id `0x4102`).
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("cISC4Occupant* null (the original dereferences it)");
        if occ.get_type() != OCCUPANT_TYPE_SIM {
            return false;
        }
        occ.is_occupant_group(SIM_OCCUPANT_GROUP)
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

/// The address of the lot (0 for None), as the crime event's `lot` is compared when selecting by
/// lot.
fn lot_addr(l: Option<&Rc<dyn LotInterface>>) -> *const () {
    l.map_or(std::ptr::null(), |l| Rc::as_ptr(l).cast::<()>())
}

/// Plain-data members of [`CrimeSimulator`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrimeSimulatorState {
    /// Set once init has run.
    pub initialized: bool,
    /// Set when loading from the save. Init does not redo the iterator or the property requester
    /// registration.
    pub loaded_from_save: bool,
    /// Two values that only pass through saving and loading.
    pub serialized_a0: u32,
    /// `serialized_a4`.
    pub serialized_a4: u32,
    /// The average crime level.
    pub average_crime: f32,
    /// The crime count for the month.
    pub monthly_crime_count: i32,
    /// The hotspot's x and z positions, and the value of the crime grid there.
    pub hotspot_x: i32,
    /// `hotspot_z`.
    pub hotspot_z: i32,
    /// `hotspot_value`.
    pub hotspot_value: i32,
    /// The cumulative factor of the laws.
    pub crime_factor: f32,
    /// The state of the idle processing.
    pub idle_state: u8,
    /// The criminal base value.
    pub criminal_base: u32,
    /// Crimes to draw in the month.
    pub crimes_to_add: u32,
    /// Census: 3 wealth levels by 4 EQ bands (EQ / 50).
    pub census: [i32; 12],
    /// Economic factors per wealth level.
    pub economic_factors: [f32; 3],
    /// The size of the tracts in the grids.
    pub tract_size: i32,
    /// Decay of the `crime_grid`.
    pub decay: f32,
    /// Factor for the non-jailed.
    pub unjailed_factor: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<CrimeSimulatorState>();
};

plain_state_accessors!(CrimeSimulator, st, {
    initialized / put_initialized: bool,
    loaded_from_save / put_loaded_from_save: bool,
    serialized_a0 / put_serialized_a0: u32,
    serialized_a4 / put_serialized_a4: u32,
    average_crime / put_average_crime: f32,
    monthly_crime_count / put_monthly_crime_count: i32,
    hotspot_x / put_hotspot_x: i32,
    hotspot_z / put_hotspot_z: i32,
    hotspot_value / put_hotspot_value: i32,
    crime_factor / put_crime_factor: f32,
    idle_state / put_idle_state: u8,
    criminal_base / put_criminal_base: u32,
    crimes_to_add / put_crimes_to_add: u32,
    census / put_census: [i32; 12],
    economic_factors / put_economic_factors: [f32; 3],
    tract_size / put_tract_size: i32,
    decay / put_decay: f32,
    unjailed_factor / put_unjailed_factor: f32,
});

/// CrimeSimulator (sizeof 0x250).
pub struct CrimeSimulator {
    /// Self handle: `as_target`, `do_idle`, `init` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<CrimeSimulatorState>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// A `RandomIterator`.
    pub random_iterator: RefCell<RandomIterator>,
    /// The city.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server (MS2).
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The occupant manager, obtained from the city.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The ordinance simulator.
    pub ordinance_simulator: RefCell<Option<Rc<dyn OrdinanceSimulatorInterface>>>,
    /// The police simulator.
    pub police_simulator: RefCell<Option<Rc<dyn PoliceSimulatorInterface>>>,
    /// The grid of crime values.
    pub crime_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// The grid of crime effects from occupants.
    pub crime_effect_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of crime events.
    pub crime_events: RefCell<Vec<CrimeEvent>>,
    pub curve_128: RefCell<ResponseCurve>,
    /// Criminals per EQ band, by wealth.
    pub eq_curves: RefCell<[ResponseCurve; 3]>,
    /// Criminals by the economic factor, per wealth.
    pub economic_curves: RefCell<[ResponseCurve; 3]>,
    /// Police minus effect -> chance that there is no crime.
    pub police_curve: RefCell<ResponseCurve>,
    /// Unjailed criminals -> crimes.
    pub criminal_curve: RefCell<ResponseCurve>,
}

impl CrimeSimulator {
    /// Creates the simulator with its random iterator flags set, idle state 6, laws factor 1.0, decay 0.5 and non-jailed factor 1.0.
    pub fn new() -> Rc<Self> {
        let mut it = RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..RandomIterator::default() };
        if it.flags != 1 {
            it.flags = 1;
            it.state = 1;
        }
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            random_iterator: RefCell::new(it),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            ordinance_simulator: RefCell::new(None),
            police_simulator: RefCell::new(None),
            crime_grid: RefCell::new(None),
            crime_effect_grid: RefCell::new(None),
            crime_events: RefCell::new(Vec::new()),
            curve_128: RefCell::new(ResponseCurve::new()),
            eq_curves: RefCell::new([ResponseCurve::new(), ResponseCurve::new(), ResponseCurve::new()]),
            economic_curves: RefCell::new([ResponseCurve::new(), ResponseCurve::new(), ResponseCurve::new()]),
            police_curve: RefCell::new(ResponseCurve::new()),
            criminal_curve: RefCell::new(ResponseCurve::new()),
            st: RefCell::new(CrimeSimulatorState {
                initialized: false,
                loaded_from_save: false,
                serialized_a0: 0,
                serialized_a4: 0,
                average_crime: 0.0,
                monthly_crime_count: 0,
                hotspot_x: 0,
                hotspot_z: 0,
                hotspot_value: 0,
                crime_factor: 1.0,
                idle_state: 6,
                criminal_base: 0,
                crimes_to_add: 0,
                census: [0; 12],
                economic_factors: [0.0; 3],
                tract_size: 0,
                decay: 0.5,
                unjailed_factor: 1.0,
            }),
        })
    }

    /// The address that the original passes as `this` (`SetVoid1`).
    pub fn this_ptr(&self) -> u64 {
        std::ptr::from_ref::<Self>(self) as u64
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Shared search for `GetNearestCrimeProp` and `GetNearestCrimeSim`. It queries occupants in a box of half-width `r` around (x, z), spanning the full height range, using a new filter that accepts all types. If the query fails, there is no list to release. Otherwise it visits occupants in list order, computes the f32 distance sqrt(dz² + (dx² + dy²)) and calls `closer` when the distance is less than the best so far. The best starts at the radius, and NaN distances never count as closer. Finally it releases the list, the filter and the manager.
    // Callers hand over a freshly made filter of a concrete type that coerces at the call.
    #[allow(clippy::needless_pass_by_value, reason = "callers build the filter handle inline and pass it owned")]
    fn for_each_nearer(
        pos: &Vector3,
        radius: f32,
        filter: Rc<dyn OccupantFilterInterface>,
        mut closer: impl FnMut(&Rc<dyn OccupantInterface>, f32, &mut f32),
    ) {
        let min = [pos.x - radius, f32::MIN, pos.z - radius];
        let max = [pos.x + radius, f32::MAX, pos.z + radius];
        let mut best = radius;
        let city = ctx().city();
        let om = city.get_occupant_manager();
        if let Some(om) = &om {
            framework::refcount::add_ref(&**om); // Takes a reference on the occupant manager.
        }
        let mut p = [0.0f32; 3];
        let om = om.expect("GetOccupantManager null (the original dereferences it)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_b_box_filter(&mut list, Some(&min), Some(&max), Some(&filter), 0xffff_ffff) {
            for occ in &list {
                occ.get_position(&mut p);
                let dx = p[0] - pos.x;
                let dy = p[1] - pos.y;
                let dz = p[2] - pos.z;
                p = [dx, dy, dz];
                let s = dx * dx + dy * dy;
                let d = (dz * dz + s).sqrt();
                if best > d {
                    closer(occ, d, &mut best);
                }
            }
            om.release_occupant_list(&mut list);
        }
        drop(list);
        framework::refcount::release(&*om); // Releases the occupant manager reference.
    }

    fn grid(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.crime_grid.borrow().clone().expect("crimeGrid null (the original does not test)")
    }

    fn effect_grid(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.crime_effect_grid.borrow().clone().expect("grid +0x98 null (the original does not test)")
    }

    /// The grid built inline in Init, `::av_lib::sim_grid::SimGrid::<u8>::new()`:
    /// it sets two of its internal fields to 1, sets the tract size from `tract_size`,
    /// sets the instance ID, and sets the tract values to 0.
    fn new_grid(&self, id: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Takes a reference on the grid. Releasing the last reference shuts the grid down.
        g.init();
        let g: Rc<dyn SimGridInterface<u8>> = g;
        g.set_tract_size(self.tract_size());
        g.set_instance_id(id);
        g.set_tract_values(0);
        g
    }

    /// Runs once. Registers the static shutdown on the main simulator handle and loads all crime types from exemplars. Returns true.
    pub fn static_init(_data: *mut c_void) -> bool {
        if STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        if let Some(app) = ctx().try_sc4() {
            app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        Self::load_all_crime_types_from_exemplars();
        true
    }

    /// Runs once. Deletes all crime types and empties the list. Returns true.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(false));
        let old = THREAD_STATE.with(|tls| std::mem::take(&mut *tls.crime_types.borrow_mut()));
        drop(old);
        true
    }

    /// Clears the crime type list, then loads each exemplar from the resource manager's available list that matches group `0x6534284a` and type id `0xea12f32c`.
    pub fn load_all_crime_types_from_exemplars() {
        let filter = ::av_res::res_filter::ResFilterFixedGroupAndTypeId::new(EXEMPLAR_TYPE, CRIME_TYPE_GROUP);
        let old = THREAD_STATE.with(|tls| std::mem::take(&mut *tls.crime_types.borrow_mut()));
        drop(old);
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let f = |k: &PersistResourceKey| filter.is_key_included(k);
        if let Some(keys) = rm.get_available_resource_list(Some(&f)) {
            for key in &keys {
                Self::load_crime_type_from_exemplar(key);
            }
        }
    }

    /// Loads one crime type from an exemplar. Reuses the existing type with the same instance id, or creates one. Resets the name, filters (all `0xffffffff`), quantity (64), and weight (10.0). Then reads the name from the exemplar string property `0x8a416b2e` (or `0xaa12fcb0`), the key, the four filters, the quantity, the fire flag and the weight. The property vector is kept.
    pub fn load_crime_type_from_exemplar(key: &PersistResourceKey) -> i32 {
        let Some(holder) = exemplar_holder(key) else { return 0 };
        let id = key.instance_id;
        let idx = THREAD_STATE.with(|tls| {
            let v = &tls.crime_types;
            let mut v = v.borrow_mut();
            if let Some(i) = v.iter().position(|t| t.id == id) {
                i
            } else {
                v.push(CrimeType::default());
                v.len() - 1
            }
        });
        let mut t = THREAD_STATE.with(|tls| tls.crime_types.borrow()[idx].clone());
        t.id = id;
        t.name = EngineString::from_str("");
        t.zone_bits = u32::MAX;
        t.building_bits_34 = u32::MAX;
        t.building_bits_38 = u32::MAX;
        t.condition_bits = u32::MAX;
        t.amount = 64;
        t.starts_fire = 0;
        t.weight = 10.0;
        let h = &*holder;
        if !::av_lib::sl_string::load_exemplar_string(
            &mut t.name,
            key.group_id,
            key.instance_id,
            PROP_CRIME_NAME_STRING,
            None,
        ) {
            get_property_string(h, PROP_CRIME_NAME, &mut t.name);
        }
        get_property_key(h, PROP_CRIME_KEY, &mut t.key);
        let mut bytes: Vec<u8> = Vec::new();
        if get_property_u8s(h, PROP_CRIME_ZONE_FILTER, &mut bytes) {
            parse_filter_data(&bytes, &mut t.zone_bits);
        }
        if get_property_u8s(h, PROP_CRIME_F34_FILTER, &mut bytes) {
            parse_filter_data(&bytes, &mut t.building_bits_34);
        }
        if get_property_u8s(h, PROP_CRIME_F38_FILTER, &mut bytes) {
            parse_filter_data(&bytes, &mut t.building_bits_38);
        }
        if get_property_u8s(h, PROP_CRIME_CONDITION_FILTER, &mut bytes) {
            parse_filter_data(&bytes, &mut t.condition_bits);
        }
        get_property_u8(h, PROP_CRIME_AMOUNT, &mut t.amount);
        get_property_u8(h, PROP_CRIME_STARTS_FIRE, &mut t.starts_fire);
        if let Some(v) = get_property_f32(h, PROP_CRIME_WEIGHT) {
            t.weight = v;
        }
        THREAD_STATE.with(|tls| tls.crime_types.borrow_mut()[idx] = t);
        0
    }

    /// Reads the simulator tunables. Defaults are tract size 2, decay 0.5 and factor 1.0. Without a tunables exemplar, it stops there. Otherwise it reads the tract size, the stored curve, decay and factor. It also replaces the default curve points with values from the property: EQ [(0,0.1),(255,0)], economic [(1,0),(2,0.1),(5,0.5)], one curve [(0,0),(1e6,5e4)], and one curve [(0,0),(255,1)].
    pub fn read_simulator_tunable_values(&self) -> i32 {
        self.put_tract_size(2);
        self.put_decay(0.5);
        self.put_unjailed_factor(1.0);
        let key = PersistResourceKey { type_id: EXEMPLAR_TYPE, group_id: TUNING_GROUP, instance_id: TUNING_INSTANCE };
        let Some(holder) = exemplar_holder(&key) else { return 0 };
        let h = &*holder;
        let mut ts = self.tract_size();
        get_property_i32(h, PROP_TRACT_SIZE, &mut ts);
        if ts <= 0 {
            ts = 2;
        }
        self.put_tract_size(ts);
        self.curve_128.borrow_mut().set_response_curve_data_from_key(&key, PROP_CURVE_128);
        let mut d = self.decay();
        if let Some(v) = get_property_f32(h, PROP_DECAY) {
            d = v;
        }
        self.put_decay(d);
        let mut u = self.unjailed_factor();
        if let Some(v) = get_property_f32(h, PROP_UNJAILED_FACTOR) {
            u = v;
        }
        self.put_unjailed_factor(u);
        let eq = [pt(0.0, 0.1), pt(255.0, 0.0)];
        let econ = [pt(1.0, 0.0), pt(2.0, 0.1), pt(5.0, 0.5)];
        for i in 0..3u32 {
            let mut c = self.eq_curves.borrow_mut();
            c[i as usize].set_response_curve_data(&eq);
            c[i as usize].set_response_curve_data_from_key(&key, PROP_EQ_CURVES + i);
            let mut c = self.economic_curves.borrow_mut();
            c[i as usize].set_response_curve_data(&econ);
            c[i as usize].set_response_curve_data_from_key(&key, PROP_ECONOMIC_CURVES + i);
        }
        let mut c = self.criminal_curve.borrow_mut();
        c.set_response_curve_data(&[pt(0.0, 0.0), pt(1_000_000.0, 50_000.0)]);
        c.set_response_curve_data_from_key(&key, PROP_CRIMINAL_CURVE);
        let mut c = self.police_curve.borrow_mut();
        c.set_response_curve_data(&[pt(0.0, 0.0), pt(255.0, 1.0)]);
        c.set_response_curve_data_from_key(&key, PROP_POLICE_CURVE);
        0
    }

    /// Deletes each crime event, releasing it, and empties the list.
    pub fn clear_crime_events(&self) {
        let old = std::mem::take(&mut *self.crime_events.borrow_mut());
        drop(old);
    }

    /// Census of residential sims. Builds population and EQ grids, zeroes each wealth row, and adds each population to the band `(int)(EQ / 50.0)`. Releases the six grids.
    pub fn do_census(&self) {
        let rs = ctx().residential_sim();
        let (mut p0, mut p1, mut p2) = (None, None, None);
        rs.get_population_grids(&mut p0, &mut p1, &mut p2);
        let (mut e0, mut e1, mut e2) = (None, None, None);
        rs.get_eq_grids(&mut e0, &mut e1, &mut e2);
        let pops = [p0, p1, p2];
        let eqs = [e0, e1, e2];
        let mut census = self.census();
        let mut econ = self.economic_factors();
        let mut ts = self.tract_size();
        let mut base = self.criminal_base();
        let mut to_add = self.crimes_to_add();
        for i in 0..3usize {
            census[i * 4..i * 4 + 4].fill(0);
            let pop = pops[i].as_ref().expect("null population grid");
            let pd = pop.get_grid_data();
            let eq = eqs[i].as_ref().expect("EQ grade null");
            let ed = eq.get_grid_data();
            let nx = pop.get_tract_count_x();
            let nz = pop.get_tract_count_z();
            for x in 0..nx.max(0).wrap::<usize>() {
                for z in 0..nz.max(0).wrap::<usize>() {
                    let band = cvttss2si(ed[x][z].get() / 50.0f32);
                    let v = i32::from(pd[x][z].get());
                    // 0xe8 + 4 * (4 * i + band): the original does not check the band.
                    let fi = (i.trunc::<i32>() * 4).wrapping_add(band);
                    let add_bits = |f: f32| f32::from_bits((f.to_bits().cast_signed()).wrapping_add(v).cast_unsigned());
                    match fi {
                        -2 => base = base.wrapping_add(v.cast_unsigned()),
                        -1 => to_add = to_add.wrapping_add(v.cast_unsigned()),
                        0..=11 => census[fi.wrap::<usize>()] = census[fi.wrap::<usize>()].wrapping_add(v),
                        12..=14 => econ[(fi - 12).wrap::<usize>()] = add_bits(econ[(fi - 12).wrap::<usize>()]),
                        15 => ts = ts.wrapping_add(v),
                        _ => panic!(
                            "DoCensus: band {band} writes outside +0xe0..+0x128 (the original corrupts the object)"
                        ),
                    }
                }
            }
        }
        self.put_census(census);
        self.put_economic_factors(econ);
        self.put_tract_size(ts);
        self.put_criminal_base(base);
        self.put_crimes_to_add(to_add);
    }

    /// Computes economic factors per wealth level. Sums the active demand values (f32) over the demand table. The factor is 2x - 1, where x = (value - min) / (max - min).
    pub fn calculate_economic_factors(&self) {
        let ds = ctx().demand_sim();
        let mut econ = self.economic_factors();
        for (w, row) in DEMAND_FACTORS.iter().enumerate() {
            let mut id = row[0];
            let mut k = 1;
            let (mut value, mut max, mut min) = (0.0f32, 0.0f32, 0.0f32);
            loop {
                let d = ds.get_demand(id, 0).expect("GetDemand null (the original does not test)");
                value += d.query_active_demand_value();
                max += d.query_active_demand_max();
                min += d.query_active_demand_min();
                id = row[k];
                k += 1;
                if id == 0 {
                    break;
                }
            }
            let x = (value - min) / (max - min);
            econ[w] = x + x + -1.0f32;
        }
        self.put_economic_factors(econ);
    }

    /// Computes the criminal base. Per wealth level, sums population times the EQ curve (points 0, 25, 50, 75), plus the total times the economic factor's curve. Each wealth level is truncated to int, and the results are added as ints.
    pub fn compute_criminal_base(&self) -> i32 {
        let census = self.census();
        let econ = self.economic_factors();
        let eq_curves = self.eq_curves.borrow();
        let econ_curves = self.economic_curves.borrow();
        let mut total = 0i32;
        for w in 0..3usize {
            let mut count = 0i32;
            let mut sum = 0.0f32;
            for k in 0..4usize {
                let n = census[w * 4 + k];
                let r = curve_output(&eq_curves[w], (k.trunc::<i32>() * 25).to_f32_lossy());
                sum += n.to_f32_lossy() * r;
                count = count.wrapping_add(n);
            }
            let r = curve_output(&econ_curves[w], econ[w]);
            let v = count.to_f32_lossy() * r;
            total = total.wrapping_add(cvttss2si(sum + v));
        }
        total
    }

    /// Decays the crime grid. Each non-zero cell becomes its value times decay, truncated to an integer and kept in the low byte. The hotspot value is then re-read from the grid.
    pub fn decay_crime_grid(&self) {
        let g = self.grid();
        let data = g.get_grid_data();
        let nx = g.get_tract_count_x();
        let nz = g.get_tract_count_z();
        let decay = self.decay();
        decay_cells(&data, nx, nz, decay);
        let (hx, hz) = (self.hotspot_x(), self.hotspot_z());
        let v = usize::try_from(hx)
            .ok()
            .zip(usize::try_from(hz).ok())
            .and_then(|(x, z)| data.get(x).and_then(|col| col.get(z)))
            .map_or(0, |c| c.get());
        self.put_hotspot_value(i32::from(v));
    }

    /// Computes the four lot bit outputs. All default to `0x80000000`. Zone maps to 1..9 and condition maps to 0..6, both by table. With a building, the two outputs become `1 << (a - 1)` and `1 << (b - 1)` from the profile values, where a zero value gives 256. Without a building, both are 256. Returns true.
    pub fn lot_bits(&self, lot: &dyn LotInterface) -> LotBits {
        let (mut zone, mut a4, mut cond) = (0x8000_0000u32, 0x8000_0000u32, 0x8000_0000u32);
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        let zm = ctx().zone_manager();
        let i = (zm.get_zone_type(x, z).cast_unsigned()).wrapping_sub(1);
        if i <= 8 {
            zone = ZONE_BITS[i as usize];
        }
        let c = lot.get_condition().0;
        if c <= 6 {
            cond = CONDITION_BITS[c as usize];
        }
        let building_bits = match lot.get_building() {
            None => 256,
            Some(b) => {
                let p = b.get_building_profile();
                let (f0, f4) = building_profile_ints(&p);
                a4 = 1u32.wrapping_shl(f4.wrapping_sub(1));
                if f0 != 0 { 1u32.wrapping_shl(f0.wrapping_sub(1)) } else { 256 }
            }
        };
        LotBits { zone, building_34: a4, building_38: building_bits, condition: cond }
    }

    /// Adds a crime event for a lot. Computes the lot bits. Each type whose four filters match adds its weight to a total. If no type matches, returns 0. Draws a uniform value in [0, total] and subtracts weights until it goes negative. The type reached, or the last one examined, becomes the event. If its fire flag is set, the lot's occupant is ignited and fire cause 2 is set. Sends message `0x0a159d95` with the type, lot and name to the member's message sink. Returns the type's quantity.
    pub fn add_crime_event(&self, lot: &Rc<dyn LotInterface>) -> u8 {
        let LotBits { zone: zb, building_34: b4, building_38: b5, condition: cb } = self.lot_bits(&**lot);
        let types = crime_types();
        if types.is_empty() {
            return 0;
        }
        let mut matched: Vec<u32> = Vec::new();
        let mut total = 0.0f32;
        let mut chosen = 0usize;
        for (i, t) in types.iter().enumerate() {
            chosen = i;
            if t.zone_bits & zb != 0
                && t.building_bits_34 & b4 != 0
                && t.building_bits_38 & b5 != 0
                && t.condition_bits & cb != 0
            {
                matched.push(i.trunc::<u32>());
                total += t.weight;
            }
        }
        if matched.is_empty() {
            return 0;
        }
        let r = with_random(|rng| rng.random_double_range_uniform(0.0, f64::from(total)));
        let mut left = r.to_f32_lossy();
        if left >= 0.0f32 {
            for &i in &matched {
                chosen = i as usize;
                let rest = left - types[chosen].weight;
                if !(rest >= 0.0f32) {
                    break;
                }
                left = rest;
            }
        }
        let t = &types[chosen];
        self.crime_events.borrow_mut().push(CrimeEvent {
            lot: Some(lot.clone()),
            crime_type: t.id,
            name: clone(&t.name),
            unknown_30: 0,
            key: t.key,
            visuals_created: 0,
        });
        if t.starts_fire != 0
            && let Some(b) = lot.get_building()
            && let Some(dl) = ctx().try_city().and_then(|c| c.get_disaster_layer())
        {
            let dm = dl.get_disaster_manager(DISASTER_FIRE);
            let fire = dm.and_then(|dm| dm.as_fire_manager());
            if let Some(fire) = fire {
                let occ = b.as_occupant();
                fire.ignite_occupant(Some(&occ));
                fire.set_cause(2);
            }
        }
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            ms2.post(
                &msg::CrimeEvent { date: t.id, lot: Some(lot.clone()), text: Some(t.name.as_str().to_string()) },
                false,
            );
        }
        t.amount
    }

    /// Adds crimes n times. Each time, picks a random lot. If one is found, computes the average of the police grid minus the deterrent grid over the lot's rectangle, and stores it in the curve. If the curve value does not exceed a uniform random draw, adds a crime event. If the event has a quantity, adds it (capped at 255) over the rectangle in tracts and updates the hotspot. Returns how many crimes were added.
    pub fn add_crimes(&self, n: i32) -> i32 {
        let grid = self.grid();
        let data = grid.get_grid_data();
        let mut added = 0i32;
        let mut i = 0i32;
        while i < n {
            let lot = ctx().try_lot_manager().and_then(|lm| lm.get_random_lot());
            if let Some(lot) = lot {
                let shift = grid.get_tract_shift();
                let mut r = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut r);
                let police = self.police_simulator.borrow().clone().expect("spPoliceSim member null");
                let pg = police.get_police_power_grid().expect("police grid null (the original does not test)");
                let w = 1i32.wrapping_sub(r.x1).wrapping_add(r.x2);
                let h = 1i32.wrapping_sub(r.y1).wrapping_add(r.y2);
                let p = i32::from(pg.get_average_value_in_cell_rect(r.x1, r.y1, w, h));
                let e = i32::from(self.effect_grid().get_average_value_in_cell_rect(r.x1, r.y1, w, h));
                let c = curve_output(&self.police_curve.borrow(), p.wrapping_sub(e).to_f32_lossy());
                let rnd = with_random(av_iface::RandomSuper::random_double_uniform);
                if !(f64::from(c) > rnd) {
                    let amount = self.add_crime_event(&lot);
                    if amount != 0 {
                        let (x1, z1, x2, z2) = (r.x1 >> shift, r.y1 >> shift, r.x2 >> shift, r.y2 >> shift);
                        let d = &data;
                        let mut x = x1;
                        while x <= x2 {
                            let mut z = z1;
                            while z <= z2 {
                                let cell = &d[x.wrap::<usize>()][z.wrap::<usize>()];
                                let mut v = i32::from(cell.get()) + i32::from(amount);
                                if v.cast_unsigned() >= 255 {
                                    v = 255;
                                }
                                cell.set(v.trunc::<u8>());
                                if self.hotspot_value() < v {
                                    self.put_hotspot_value(v);
                                    self.put_hotspot_x(x);
                                    self.put_hotspot_z(z);
                                }
                                z += 1;
                            }
                            x += 1;
                        }
                        added += 1;
                    }
                }
            }
            i += 1;
        }
        added
    }

    /// Computes the average crime. Sums the crime grid cells whose city cell (tract times tract size) has a non-zero zone type, then divides as f32 by that count. A zero count yields 0/0.
    pub fn compute_average_crime(&self) {
        let zm = ctx().zone_manager();
        let g = self.grid();
        let data = g.get_grid_data();
        let nx = g.get_tract_count_x();
        let nz = g.get_tract_count_z();
        let ts = g.get_tract_size();
        let mut cx = 0i32;
        let mut sum = 0u64;
        let mut count = 0u64;
        #[allow(clippy::needless_range_loop, reason = "the bound is the tract count, not the slice length")]
        for x in 0..nx.max(0).wrap::<usize>() {
            if nz > 0 {
                let mut cz = 0i32;
                #[allow(clippy::needless_range_loop, reason = "the bound is the tract count, not the slice length")]
                for z in 0..nz.wrap::<usize>() {
                    if zm.get_zone_type(cx, cz) != 0 {
                        sum = sum.wrapping_add(u64::from(data[x][z].get()));
                        count = count.wrapping_add(1);
                    }
                    cz = cz.wrapping_add(ts);
                }
            }
            cx = cx.wrapping_add(ts);
        }
        self.put_average_crime(sum.cast_signed().to_f32_lossy() / count.cast_signed().to_f32_lossy());
    }

    /// Monthly state machine. The argument is unused. State 0 moves to 1. State 1 runs the census and factors and moves to 2. State 2 computes the criminal base and moves to 3. State 3 sets the crime count to the curve value for free occupants (when jailed is below base), plus the reset-unjailed amount, scaled by the factor and rounded to the nearest integer, then moves to 4. State 4 decays the grid, clears events, adds crimes, processes monthly police stats and computes the average, then moves to 5. State 5 sends message `0x88ea4dff` with this simulator and moves to 6.
    pub fn do_idle(&self, _p: u32) {
        match self.idle_state() {
            0 => {
                if self.initialized() {
                    self.put_idle_state(1);
                }
            }
            1 => {
                self.do_census();
                self.calculate_economic_factors();
                self.put_idle_state(2);
            }
            2 => {
                let b = self.compute_criminal_base();
                self.put_criminal_base(b.cast_unsigned());
                self.put_idle_state(3);
            }
            3 => {
                let ps = ctx().police_sim();
                let jailed = ps.get_jail_population().cast_unsigned();
                let unjailed = ps.reset_unjailed_criminals();
                let base = self.criminal_base();
                let f = self.unjailed_factor();
                let crime_count = if jailed < base {
                    let d = base.wrapping_sub(jailed).cast_signed();
                    let r = curve_output(&self.criminal_curve.borrow(), d.to_f32_lossy());
                    cvttss2si(r).wrapping_add(cvttss2si(unjailed.to_f32_lossy() * f)).cast_unsigned()
                } else {
                    cvttss2si(unjailed.to_f32_lossy() * f).cast_unsigned()
                };
                self.put_crimes_to_add(crime_count);
                let x = crime_count.to_f32_lossy() * self.crime_factor() + 12_582_912.0f32;
                self.put_crimes_to_add(x.to_bits().wrapping_add(0xb4c0_0000));
                self.put_idle_state(4);
            }
            4 => {
                self.decay_crime_grid();
                self.clear_crime_events();
                let n = self.add_crimes(self.crimes_to_add().cast_signed());
                self.put_monthly_crime_count(n);
                if let Some(ps) = ctx().try_police_sim() {
                    ps.process_monthly_crime_stats();
                }
                self.compute_average_crime();
                self.put_idle_state(5);
            }
            5 => {
                let ms2 = self.ms2.borrow().clone();
                if let Some(ms2) = ms2 {
                    let simulator = self.me.upgrade().map(|r| r as Rc<dyn CrimeSimulatorInterface>);
                    ms2.post(&msg::CrimeMonthDone { simulator_ptr: self.this_ptr(), simulator }, false);
                }
                self.put_idle_state(6);
            }
            _ => {}
        }
    }

    /// Reacts to an occupant being added or removed. If the occupant lacks property `0xca5b9306`, does nothing. Otherwise adds a radius effect to the grid at the occupant's tract. The radius is b[1] divided by the tract size, and the value is b[0], positive on insert and negative on removal.
    pub fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>, inserted: bool) {
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let Some(prop) = holder.get_property(PROP_CRIME_EFFECT) else { return };
        let var = prop.get_property_value();
        let bytes = var.uint8_values();
        // The count is not checked: a short array reads as 0.
        let b0 = i32::from(bytes.first().copied().unwrap_or_default());
        let b1 = i32::from(bytes.get(1).copied().unwrap_or_default());
        let amount = (if inserted { b0 } else { b0.wrapping_neg() }).to_f32_lossy();
        let grid = self.effect_grid();
        let radius = b1.to_f32_lossy() / grid.get_tract_size().to_f32_lossy();
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let (mut tx, mut tz) = (0i32, 0i32);
        grid.position_to_tract(pos[0], pos[2], &mut tx, &mut tz);
        let data = grid.get_grid_data();
        let w = grid.get_tract_count_x();
        let h = grid.get_tract_count_z();
        add_radius_effect(&data, w, h, tx, tz, radius, amount, 0.0);
    }

    /// Returns the simulator type id `0x27567222`.
    pub fn get_simulator_type(&self) -> u32 {
        SIMULATOR_TYPE
    }
}

/// The occupant in the `Object` slot of OccupantInserted/OccupantRemoved.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

impl Drop for CrimeSimulator {
    /// Destructor. Frees the curves, the event vector and the iterator through their drops.
    fn drop(&mut self) {}
}

impl Object for CrimeSimulator {
    // Answers the simulator's interface queries. AddRef increments the count. Release decrements it while the count is at least 2. Otherwise it shuts down and drops the simulator, returning 0.
    framework::interfaces! { CrimeSimulator [ref_count => CrimeSimulatorInterface::shutdown] {
        dyn Object,
        dyn MessageTarget2Interface,
        dyn CrimeSimulatorInterface,
        dyn PropRequester,
        dyn Serializable,
    } }
}

impl MessageTarget2Interface for CrimeSimulator {
    /// Occupant insertion or removal without the occupant-changed notification updates the effect grid.
    /// Re-reads the laws factor on one notification, and re-reads the tunables (by group and instance) or the building types (by group) on others.
    /// The idle notification and the ignored `GetData3` message run `DoIdle`; the restart notification resets state to 6.
    /// Always returns true. The first message-id range check is signed.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        if (t.cast_signed()) <= 0x66956813 {
            if t.wrapping_sub(MSG_OCCUPANT_INSERTED) >= 2 {
                if t != MSG_RESOURCE_RELOADED {
                    if t != MSG_ORDINANCE_CHANGED {
                        return true;
                    }
                    let ord = self.ordinance_simulator.borrow().clone().expect("spOrdinanceSim member null");
                    self.put_crime_factor(ord.get_cumulative_factor(ORDINANCE_CRIME_FACTOR, 0));
                    return true;
                }
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                if d1 == TUNING_GROUP && d2 == TUNING_INSTANCE {
                    self.read_simulator_tunable_values();
                    return true;
                }
                if d1 != CRIME_TYPE_GROUP {
                    return true;
                }
                Self::load_all_crime_types_from_exemplars();
                return true;
            }
            let occ = msg_occupant(msg).expect("GetVoid1 null (the original does not test)");
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            if holder.has_property(PROP_NO_CRIME_EFFECT) {
                return true;
            }
            self.do_occupant_changed(&occ, t == MSG_OCCUPANT_INSERTED);
            return true;
        }
        match t {
            MSG_SIM_0X6695681A => {
                let _ = msg.get_data(3);
            }
            MSG_SIM_0X66956814 => {}
            MSG_SIM_0X66956816 => {
                if self.idle_state() == 6 {
                    self.put_idle_state(0);
                }
                return true;
            }
            _ => return true,
        }
        self.do_idle(0);
        true
    }
}

impl CrimeSimulator {
    /// Returns false unless the version is 6. This is the inverse of `write`: the events read are appended to the end of the vector with their visuals-created flag cleared, a further flag is set to 1, and it returns false if the stream reports an error.
    /// An event count above [`MAX_VECTOR_COUNT`](::av_lib::load_save_help::MAX_VECTOR_COUNT), or an event the record cannot supply, fails the read there.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 6 {
            return Err(LoadError::UnsupportedVersion { expected: 6, got: u32::from(version) });
        }
        let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.crime_grid.borrow_mut() = g;
        let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.crime_effect_grid.borrow_mut() = g;
        if !::av_lib::load_save_help::read_random_iterator(s, &mut self.random_iterator.borrow_mut()) {
            return Err(LoadError::StreamError);
        }
        let mut u = self.serialized_a0();
        s.get_uint32(&mut u);
        self.put_serialized_a0(u);
        let mut u = self.serialized_a4();
        s.get_uint32(&mut u);
        self.put_serialized_a4(u);
        let mut f = self.average_crime();
        s.get_float32(&mut f);
        self.put_average_crime(f);
        let mut f = self.crime_factor();
        s.get_float32(&mut f);
        self.put_crime_factor(f);
        let mut u = self.monthly_crime_count().cast_unsigned();
        s.get_uint32(&mut u);
        self.put_monthly_crime_count(u.cast_signed());
        let mut v = self.hotspot_x();
        s.get_sint32(&mut v);
        self.put_hotspot_x(v);
        let mut v = self.hotspot_z();
        s.get_sint32(&mut v);
        self.put_hotspot_z(v);
        let mut v = self.hotspot_value();
        s.get_sint32(&mut v);
        self.put_hotspot_value(v);
        if self.hotspot_x() < 0 || self.hotspot_z() < 0 {
            self.put_hotspot_x(0);
            self.put_hotspot_z(0);
            self.put_hotspot_value(0);
        }
        let mut count = 0i32;
        s.get_sint32(&mut count);
        if count.max(0).cast_unsigned() > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return Err(LoadError::StreamError);
        }
        for _ in 0..count.max(0) {
            let mut ev = CrimeEvent {
                lot: ::av_lib::load_save::read_serializable(s, false).ok().flatten(),
                ..CrimeEvent::default()
            };
            s.get_uint32(&mut ev.crime_type);
            s.get_gz_str(&mut ev.name);
            ::av_lib::load_save_help::read_resource_key(s, &mut ev.key);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            ev.visuals_created = 0;
            self.crime_events.borrow_mut().push(ev);
        }
        self.put_loaded_from_save(true);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for CrimeSimulator {
    /// Writes version 6 as a u16, then the two grids, the random iterator, two further fields, the average crime, the factor, the month and the hotspot, then the event count and each event (lot, type, name, key).
    /// Returns false if the stream reports an error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(6);
        let g = self.crime_grid.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        let g = self.crime_effect_grid.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        ::av_lib::load_save_help::write_random_iterator(s, &self.random_iterator.borrow());
        s.set_uint32(self.serialized_a0());
        s.set_uint32(self.serialized_a4());
        s.set_float32(self.average_crime());
        s.set_float32(self.crime_factor());
        s.set_uint32(self.monthly_crime_count().cast_unsigned());
        s.set_sint32(self.hotspot_x());
        s.set_sint32(self.hotspot_z());
        s.set_sint32(self.hotspot_value());
        let events = self.crime_events.borrow().clone();
        s.set_sint32(events.len().trunc::<i32>());
        for ev in &events {
            ::av_lib::load_save::write_serializable_rc(s, ev.lot.as_ref());
            s.set_uint32(ev.crime_type);
            s.set_gz_str(&ev.name);
            ::av_lib::load_save_help::write_resource_key(s, &ev.key);
        }
        !s.get_error()
    }
    /// Boolean form of `CrimeSimulator::read_checked` for the stream contract.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }
    framework::gzclsid! {
        /// Returns the class identifier for the crime simulator.
        return CLSID_CRIME_SIMULATOR
    }
}

impl PropRequester for CrimeSimulator {
    /// Returns the requested share for a cell rectangle. It takes the average crime value over the rectangle `(x1, y1, x2 - x1, y2 - y1)` from the crime grid, normalises the u8 value by dividing by 255.0, applies the response curve, and rounds the result to an integer using the float magic-number trick (adding 1.5 * 2^23 and offsetting the bits by 0xb4c00000).
    fn get_requested_share(&self, rect: &GridRect<i32>) -> i32 {
        let g = self.grid();
        let v = g.get_average_value_in_cell_rect(
            rect.x1,
            rect.y1,
            rect.x2.wrapping_sub(rect.x1),
            rect.y2.wrapping_sub(rect.y1),
        );
        let x = f32::from(v) / 255.0f32;
        let y = curve_output(&self.curve_128.borrow(), x);
        (y + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
    }
    /// Returns the requester satisfaction ID.
    fn get_requester_satisfaction_id(&self) -> i32 {
        REQUESTER_SATISFACTION_ID
    }
    /// Reports that this simulator uses a custom prop selector, so this always returns true.
    fn uses_custom_prop_selector(&self) -> bool {
        true
    }
    /// Selects one prop from the candidates for the given position. It looks up the lot at (x, z) without creating one. Each prop's type is checked: type 0 counts as generic, and any other type counts as matched if some crime event has that type on the same lot (compared by identity). An empty list returns 0 without drawing a random number. If there are matched props, one is picked uniformly at random from them; otherwise one is picked from the generic props; if neither exists, returns 0.
    fn select_prop(&self, candidates: &[u32], x: i32, z: i32) -> u32 {
        let pm = ctx().try_prop_manager();
        let lot = ctx().lot_manager().get_lot(x, z, false);
        let lot = lot_addr(lot.as_ref());
        let mut generic: Vec<u32> = Vec::with_capacity(candidates.len());
        let mut matched: Vec<u32> = Vec::with_capacity(candidates.len());
        if candidates.is_empty() {
            return 0;
        }
        let pm = pm.expect("SL::spPropManager null (the original dereferences it)");
        let (mut n_generic, mut n_matched) = (0u32, 0u32);
        for &id in candidates {
            let t = pm.get_prop_profile(id).prop_m1968675627;
            if t == 0 {
                generic.push(id);
                n_generic = n_generic.wrapping_add(1);
            } else if self.crime_events.borrow().iter().any(|e| e.crime_type == t && lot_addr(e.lot.as_ref()) == lot) {
                matched.push(id);
                n_matched = n_matched.wrapping_add(1);
            }
        }
        if n_matched != 0 {
            let i = with_random(|r| r.random_uint32_uniform(n_matched));
            return matched[i as usize];
        }
        if n_generic != 0 {
            let i = with_random(|r| r.random_uint32_uniform(n_generic));
            return generic[i as usize];
        }
        0
    }
}

impl CrimeSimulatorInterface for CrimeSimulator {
    /// Initialises the simulator, and does nothing after the first call. It runs static initialisation and the tunables, and registers the simulator with the simulation agent scheduler in phases 4, 6 and 10 under the name "cSC4CrimeSimulator". It subscribes to the four notifications on the message bus and acquires the city, occupant manager, ordinance and police simulators, and the two grids, each only if it is still unset. Without a read save, it sets the iterator rectangle and registers as a requester with the property developer. Finally it clears the hotspot and resets the factor to 1.0.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        Self::static_init(std::ptr::null_mut());
        self.read_simulator_tunable_values();
        if let Some(sim) = ctx().try_simulator() {
            let name = EngineString::from_str("cSC4CrimeSimulator");
            let t = self.as_target();
            sim.add_agent(t.as_ref(), 4, &name, 2);
            sim.add_agent(t.as_ref(), 6, &name, 2);
            sim.add_agent(t.as_ref(), 10, &name, 2);
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2();
            *self.ms2.borrow_mut() = ms2.clone();
            if let (Some(ms2), Some(t)) = (ms2, self.as_target()) {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
        }
        if self.city.borrow().is_none() {
            let c = ctx().try_city();
            *self.city.borrow_mut() = c;
        }
        if self.occupant_manager.borrow().is_none() {
            let om = self.city.borrow().clone().and_then(|c| c.get_occupant_manager());
            *self.occupant_manager.borrow_mut() = om;
        }
        if self.ordinance_simulator.borrow().is_none() {
            let o = ctx().try_ordinance_sim();
            *self.ordinance_simulator.borrow_mut() = o;
        }
        if self.police_simulator.borrow().is_none() {
            let p = ctx().try_police_sim();
            *self.police_simulator.borrow_mut() = p;
        }
        if self.crime_grid.borrow().is_none() {
            let g = self.new_grid(CRIME_GRID_ID);
            *self.crime_grid.borrow_mut() = Some(g);
        }
        if self.crime_effect_grid.borrow().is_none() {
            let g = self.new_grid(CRIME_EFFECT_GRID_ID);
            *self.crime_effect_grid.borrow_mut() = Some(g);
        }
        if !self.loaded_from_save() {
            let g = self.grid();
            let nx = g.get_tract_count_x();
            let nz = g.get_tract_count_z();
            {
                let mut it = self.random_iterator.borrow_mut();
                it.rect.left = 0;
                it.rect.top = 0;
                it.rect.right = nx.wrapping_sub(1);
                it.rect.bottom = nz.wrapping_sub(1);
                if nx <= 0 {
                    it.rect.right = 0;
                }
                if nz <= 0 {
                    it.rect.bottom = 0;
                }
                it.state = 1;
            }
            if let Some(pd) = ctx().try_prop_developer() {
                let me = self.me.upgrade().map(|r| r as Rc<dyn PropRequester>);
                pd.add_prop_requester(me.as_ref());
            }
        }
        self.put_hotspot_x(0);
        self.put_hotspot_z(0);
        self.put_hotspot_value(0);
        self.put_crime_factor(1.0);
        true
    }

    /// Shuts the simulator down, and does nothing after the first call. It shuts down and releases the grids, releases the police and ordinance simulators, the occupant manager and the city, clears the crime events, removes the four notifications from the message bus and releases it, and removes the simulator from the city's simulator agent.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        let g = self.crime_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        let g = self.crime_effect_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        drop(self.police_simulator.borrow_mut().take());
        drop(self.ordinance_simulator.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        self.clear_crime_events();
        let ms2 = self.ms2.borrow_mut().take();
        if let (Some(ms2), Some(t)) = (ms2, self.as_target()) {
            SUBSCRIPTIONS_2.remove(&*ms2, &t);
        }
        if let Some(sim) = ctx().try_city().and_then(|c| c.get_simulator()) {
            sim.remove_agent_by_target(self.as_target().as_ref());
        }
        true
    }

    /// Returns the crime grid, with a new reference added.
    fn get_crime_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.crime_grid.borrow().clone()
    }
    /// Returns the average crime value truncated to an integer, keeping only its low byte. Values of 2^31 or more give 0 rather than saturating to 255.
    fn get_average_crime(&self) -> i32 {
        i32::from(cvttss2si(self.average_crime()).trunc::<u8>())
    }
    /// Returns the monthly crime count.
    fn get_monthly_crime_count(&self) -> i32 {
        self.monthly_crime_count()
    }
    /// Reports the crime hotspot. Returns false if the hotspot value is 0 or less. Otherwise it writes the low byte of the value to `a0`, and writes the hotspot's x and z positions multiplied by the crime grid's tract size (32-bit multiply) to `a1` and `a2`. Each output is written only if its pointer is not null. Returns true.
    fn get_crime_hotspot(&self, out_value: Option<&mut u8>, out_x: Option<&mut i32>, out_z: Option<&mut i32>) -> bool {
        let v = self.hotspot_value();
        if v <= 0 {
            return false;
        }
        if let Some(p) = out_value {
            *p = v.trunc::<u8>();
        }
        if let Some(p) = out_x {
            let x = self.hotspot_x();
            *p = self.grid().get_tract_size().wrapping_mul(x);
        }
        if let Some(p) = out_z {
            let z = self.hotspot_z();
            *p = self.grid().get_tract_size().wrapping_mul(z);
        }
        true
    }
    /// Returns the nearest crime-capable sim occupant to the given position, searching within the given distance. The returned pointer is handed out without taking its own reference.
    fn get_nearest_crime_sim(&self, vector: &Vector3, distance: f32) -> Option<Rc<dyn AutomatonInterface>> {
        let mut result: Option<Rc<dyn AutomatonInterface>> = None;
        Self::for_each_nearer(vector, distance, CrimeSimOccupantFilter::new(), |occ, d, best| {
            if let Some(a) = occ.as_automaton() {
                *best = d;
                result = Some(a);
            }
        });
        result
    }
    /// Returns the nearest crime prop occupant to the given position, searching within the given distance. Only occupants whose state is 0 qualify. The returned pointer is handed out without taking its own reference.
    fn get_nearest_crime_prop(&self, vector: &Vector3, distance: f32) -> Option<Rc<dyn PropOccupantInterface>> {
        let mut result: Option<Rc<dyn PropOccupantInterface>> = None;
        Self::for_each_nearer(vector, distance, CrimePropOccupantFilter::new(), |occ, d, best| {
            if let Some(p) = occ.as_prop_occupant()
                && p.get_state() == 0
            {
                *best = d;
                result = Some(p);
            }
        });
        result
    }
    /// Fills the incident array with one entry per crime event, sized to the event count. For each event with a lot, it converts the lot's centre to a cell position and stores the key, type and visuals. Events without a lot keep their default values. Returns true if there is at least one event.
    fn get_crime_incident_array(&self, out_crime_incidents: &mut Vec<CrimeSimulatorCrimeIncident>) -> bool {
        let events = self.crime_events.borrow().clone();
        let n = events.len().trunc::<i32>();
        let city = ctx().try_city();
        out_crime_incidents.resize(i64::from(n).wrap::<usize>(), CrimeSimulatorCrimeIncident::default());
        for (i, ev) in events.iter().enumerate().take(n.max(0).wrap::<usize>()) {
            let Some(lot) = ev.lot.as_ref() else { continue };
            let mut c = [0.0f32; 3];
            lot.get_center(&mut c);
            let city = city.as_ref().expect("SL::spCity null (the original dereferences it)");
            let (mut x, mut z) = (out_crime_incidents[i].cell_x, out_crime_incidents[i].cell_z);
            city.position_to_cell(c[0], c[2], &mut x, &mut z);
            let out = &mut out_crime_incidents[i];
            out.cell_x = x;
            out.cell_z = z;
            out.record_value_10 = ev.key.type_id;
            out.record_value_14 = ev.key.group_id;
            out.record_value_18 = ev.key.instance_id;
            out.record_value_8 = ev.crime_type;
            out.byte_c = ev.visuals_created;
        }
        n > 0
    }
    /// Returns false if the index is out of range. Otherwise it sets the visuals-created flag on the event at that index.
    fn set_visuals_created(&self, index: u32, visuals_created: bool) -> bool {
        match self.crime_events.borrow_mut().get_mut(index as usize) {
            Some(e) => {
                e.visuals_created = u8::from(visuals_created);
                true
            }
            None => false,
        }
    }
    /// Returns false if the index is out of range. Otherwise it returns whether the event's visuals-created flag is set.
    fn get_visuals_created(&self, index: u32) -> bool {
        self.crime_events.borrow().get(index as usize).is_some_and(|e| e.visuals_created != 0)
    }
}

#[cfg(test)]
mod tests_census;
#[cfg(test)]
mod tests_cycle;
#[cfg(test)]
mod tests_events;
#[cfg(test)]
mod tests_grid;
#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod tests_parallel_decay {
    use super::*;

    fn grid(side: usize) -> Vec<Vec<Cell<u8>>> {
        (0..side).map(|x| (0..side).map(|z| Cell::new(((x * 131 + z * 17) % 256) as u8)).collect()).collect()
    }

    fn flat(g: &[Vec<Cell<u8>>]) -> Vec<u8> {
        g.iter().flatten().map(Cell::get).collect()
    }

    /// Behaviour: the crime decay gives the same grid sequentially, on one thread and on eight. Why: every cell is independent, so the pool must not change a value.
    #[test]
    fn crime_decay_is_identical_for_any_thread_count() {
        let side = 200usize; // 40000 cells, above the pool threshold
        let n = side as i32;
        let expected: Vec<u8> = flat(&grid(side))
            .iter()
            .map(|&v| if v != 0 { cvttss2si(f32::from(v) * 0.93).trunc::<u8>() } else { 0 })
            .collect();
        assert_ne!(expected, flat(&grid(side)));
        for threads in [1, 8] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("thread pool");
            let got = pool.install(|| {
                let g = grid(side);
                decay_cells(&g, n, n, 0.93);
                flat(&g)
            });
            assert_eq!(got, expected, "{threads} threads");
        }
    }
}
