use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::*;

/// Serializable.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Object.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// The occupant types accepted outright by `is_occupant_included`.
pub const BLOCKING_TYPES: [u32; 4] = [0x2781_28a0, 0x6a11_bd2b, 0x7475_8926, 0xa823_821e];
/// The network occupant type, accepted when the network flags of the queried interface meet 0x1f4f.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// The IID `IsOccupantIncluded` asks a network occupant for (NetworkOccupantInterface).
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// The network-type mask of `IsOccupantIncluded`.
pub const NETWORK_TYPE_MASK: u16 = 0x1f4f;

/// `FloraBlockingOccupantFilter`: an occupant filter (its refcount is not behaviour: the trait
/// defaults) whose `IsOccupantIncluded` and Write are its own.
pub struct FloraBlockingOccupantFilter {}

impl FloraBlockingOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {})
    }

    /// Reads the network-type flags of an occupant. Queries it for the network occupant interface; if that is absent, returns None. Otherwise reads the network flag word (its low 16 bits) and releases the interface by dropping the Rc.
    fn network_type_flags(occ: &dyn OccupantInterface) -> Option<u16> {
        let net = occ.as_network_occupant()?;
        Some(net.get_network_flag().trunc::<u16>())
    }
}

// Dropping the filter releases nothing beyond the base filter's state.

impl Object for FloraBlockingOccupantFilter {
    // Answers queries for the occupant filter and serializable interfaces, and for interface id 1.
    framework::interfaces! { FloraBlockingOccupantFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for FloraBlockingOccupantFilter {
    /// Accepts occupants whose type is `0x278128a0`, `0x6a11bd2b`, `0x74758926` or `0xa823821e`. For type `0xc772bf98`, queries the occupant for the network occupant interface; returns false if it is absent, otherwise accepts it when its network flags & `0x1f4f` are nonzero, then releases it. All other types are rejected.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("cISC4Occupant*");
        let t = occ.get_type();
        if BLOCKING_TYPES.contains(&t) {
            return true;
        }
        if t == OCCUPANT_TYPE_NETWORK {
            return match Self::network_type_flags(&**occ) {
                None => false,
                Some(f) => f & NETWORK_TYPE_MASK != 0,
            };
        }
        false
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

impl Serializable for FloraBlockingOccupantFilter {
    /// Writes nothing and always reports failure.
    fn write(&self, _a0: &dyn OStream) -> bool {
        false
    }
    /// Reads a 16-bit value, which must equal 3, then succeeds only if the stream reports no error.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut v = 0u16;
        istream.get_uint16(&mut v);
        v == 3 && !istream.get_error()
    }
    framework::gzclsid! {
        /// Class id of the occupant filter: `0xa9c74dc9`.
        return 0xa9c7_4dc9
    }
}

/// Resets the flora type list and family map to their empty initial state. The header constants (kPercentage*, `k_zero/k_one`, kColorToLuminance, kColor* and kColorARGB8* tables) are defined once where their types live. The static flora data map is declared with the class.
pub fn global_init() {
    THREAD_STATE.with(|tls| tls.flora_type_array.borrow_mut().clear());
    THREAD_STATE.with(|tls| tls.flora_family_map.borrow_mut().clear());
}

// Covers construction, static data, Init, Shutdown, Write/Read, the daily and monthly simulation, seeding, and the terrain and occupant hooks.
// COM pointers are `Rc`: cloning stands in for AddRef and dropping for Release. Add/release pairs that cancel within one function are omitted. Clearing the list on drop releases the occupants it holds.

use std::ffi::c_void;

use ::av_lib::load_save::{AutoLoadStream, AutoSaveStream};
use ::av_lib::load_save_help::{
    LoadError, RandomIterator, read_i32_checked, read_occupant_list, read_random_iterator, read_rz_random,
    read_u32_checked, write_occupant_list, write_random_iterator, write_rz_random,
};
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;
use framework::string::EngineString;

/// Class id reported for the flora simulator.
pub const CLSID_FLORA_SIMULATOR: u32 = 0xc990_c034;
/// Interface id of the second message-target interface, the subobject at offset 8.
pub const IID_FLORA_SIM_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// The occupant type of the flora occupants (the `GetOccupants` filters, `DoOccupantRemoved`).
pub const OCCUPANT_TYPE_FLORA: u32 = 0x7475_8926;
/// cISCResExemplar, the IID `GetResource` is asked for.
pub const IID_RES_EXEMPLAR_QI: u32 = 0xa521_60f5;
/// Messages registered by Init, in order.
pub const FLORA_MESSAGES_INIT: Subscriptions = subscriptions![
    msg::TerrainEditA,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::ExemplarChanged,
    msg::AdvisorSystemB,
    msg::SeedingOn,
    msg::CmdPlaceFlora
];
/// Messages removed by Shutdown, in order.
pub const FLORA_MESSAGES_SHUTDOWN: Subscriptions = subscriptions![
    msg::SeedingOn,
    msg::AdvisorSystemB,
    msg::ExemplarChanged,
    msg::TerrainEditA,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::CmdPlaceFlora
];
/// The `PlaceFlora` command, as registered with the command server in Init and removed in Shutdown.
pub const CMD_PLACE_FLORA: u32 = <msg::CmdPlaceFlora as MessageId>::ID;
/// The cheat id of the make-flora-available cheat code.
pub const CHEAT_MAKE_FLORA_AVAILABLE: u32 = 0x095b_dc9c;
/// The message `PostFloraTypesUpdatedMessage` posts.
pub const MSG_FLORA_TYPES_UPDATED: u32 = <msg::FloraTypesUpdated as MessageId>::ID;
/// The occupant message of the state changes.
pub const MSG_FLORA_OCCUPANT_STATE: u32 = <msg::OccupantChanged as MessageId>::ID;
/// The tunables exemplar (type 0x6534284a, group 0x7a4a8458, instance 0x1a2fdb6a).
const FLORA_TUNABLES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x7a4a_8458, instance_id: 0x1a2f_db6a };
/// The obliterated-flora records of the city segment: type, group of the count, group of each.
const OBLITERATED_TYPE: u32 = 0xc9bb_3fc6;
const OBLITERATED_COUNT_GROUP: u32 = 0xc9bb_3fc7;
const OBLITERATED_OCCUPANT_GROUP: u32 = 0x4a66_4f83;
/// The occupant types `DoOccupantInserted` reacts to (building, network).
const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
const OCCUPANT_TYPE_NETWORK_INSERTED: u32 = 0xc772_bf98;

thread_local! {
    /// Static flora data keyed by id, shared via Rc.
    pub static STATIC_FLORA_DATA_MAP: RefCell<BTreeMap<u32, Rc<StaticFloraData>>> = const { RefCell::new(BTreeMap::new()) };
    /// Whether the static flora data has been initialized.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// The map's `find` as the original inlines it: `lower_bound`, then the key must not be greater.
pub fn static_flora_data(t: u32) -> Option<Rc<StaticFloraData>> {
    STATIC_FLORA_DATA_MAP.with(|m| m.borrow().get(&t).cloned())
}

/// The bare `lower_bound` `DoMonthlySimulation` uses (no end or key check: past the end the original
/// reads the map header; here it panics).
fn static_flora_data_lower_bound(t: u32) -> Rc<StaticFloraData> {
    STATIC_FLORA_DATA_MAP
        .with(|m| m.borrow().range(t..).next().map(|(_, v)| v.clone()))
        .expect("mStaticFloraDataMap lower_bound past the end (the original reads the header)")
}

pub use av_iface::types::StaticFloraData;

use framework::x86::cvttss2si64;

/// Floors `v` with the magic-constant trick: `bits(-0.5 + v + 12582912) - 0x4b400000`, adding one more when `v` equals that value plus one exactly, which covers the floor in the range the trick handles.
pub fn floor_magic(v: f32) -> i32 {
    let t = (-0.5f32 + v) + 12_582_912.0f32;
    let bits = t.to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if v == hi.to_f32_lossy() { hi } else { lo }
}

/// Elevation index: the difference between sea level and altitude (`sea - alt` when the flag is set, otherwise `alt - sea`), times `0xd0`, rounded down and clamped to 0..=15.
pub fn elevation_index(sea: f32, alt: f32, fd0: f32, inverted: bool) -> i32 {
    let d = if inverted { (sea - alt) * fd0 } else { (alt - sea) * fd0 };
    let n = floor_magic(d);
    let r = if n < 16 { n } else { 15 };
    if n > 0 { r } else { 0 }
}

/// Largest number of obliterated flora occupants read from a new-city segment.
const MAX_OBLITERATED_FLORA: u32 = 1 << 20;
/// Largest number of seeds dropped in one month; the computed tunable is far below it.
const MAX_SEEDS_PER_MONTH: u32 = 1 << 16;

/// Cells per month: multiply, divide, then shift right by two. A zero `f68` counts as one pass.
pub fn cells_per_month(f5c: i32, f60: i32, f68: u32) -> u32 {
    ((f60.wrapping_mul(f5c).cast_unsigned()) / f68.max(1)) >> 2
}

/// Seeds per month, computed from the tunable values.
pub fn seeds_per_month(f70: u32, f54: f32, f58: f32) -> u32 {
    let a = cvttss2si64((f70.to_f32_lossy()) * f54).trunc::<u32>();
    (cvttss2si64((a.to_f32_lossy()) * f58).trunc::<u32>()) >> 20
}

// The property helper GetPropertyValue (from Lib): local copies as in aura_simulator.rs.
// GetProperty; none gives false and leaves the output alone.

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_u32;

fn flora_sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The interface lookup (0xc83dd057) of a listed occupant.
fn qi_flora_occupant(occ: &dyn OccupantInterface) -> Option<Rc<dyn FloraOccupantInterface>> {
    occ.as_flora_occupant()
}

/// `SL::spCommandServer` as CommandServerInterface. Init and Shutdown call it without testing the
/// pointer: null crashes the original.
fn flora_command_server() -> Rc<dyn ::av_lib::command_support::CommandServerReg> {
    ctx().command_server()
}

/// Name under which the `PlaceFlora` command is registered.
pub const CMD_PLACE_FLORA_NAME: &str = "PlaceFlora";

/// Registers the `PlaceFlora` command (id `0xab99a64b`) with the command server during Init, with null as the last argument.
fn command_server_register_place_flora() {
    flora_command_server().register_command(CMD_PLACE_FLORA, CMD_PLACE_FLORA_NAME, None);
}

/// Unregisters command `0xab99a64b` from the command server on Shutdown.
fn command_server_unregister_place_flora() {
    flora_command_server().unregister_command(CMD_PLACE_FLORA);
}

/// String that triggers the make-flora-available cheat code: `Flora`.
pub const CHEAT_MAKE_FLORA_AVAILABLE_STRING: &str = "Flora";

/// When a cheat manager is present, registers the make-flora-available cheat code (id `0x95bdc9c`) with the string `Flora`, then adds a notification for it on this simulator's message target.
fn ccm_register_make_flora_available(target: &TargetRef) {
    let ccm = ctx().ccm();
    ccm.register_cheat_code(CHEAT_MAKE_FLORA_AVAILABLE, CHEAT_MAKE_FLORA_AVAILABLE_STRING);
    ccm.add_notification2(target, CHEAT_MAKE_FLORA_AVAILABLE);
}

/// When a cheat manager is present, removes the make-flora-available notification from this simulator's message target, then unregisters the cheat code (id `0x95bdc9c`).
fn ccm_unregister_make_flora_available(target: &TargetRef) {
    let ccm = ctx().ccm();
    ccm.remove_notification2(target, CHEAT_MAKE_FLORA_AVAILABLE);
    ccm.unregister_cheat_code(CHEAT_MAKE_FLORA_AVAILABLE);
}

/// Reads the segment stored at offset `0x208` of the new city specification. When it is non-null, it is passed to the obliterated-flora loader; nothing is loaded when it is null.
fn new_city_spec_obliterated_segment(spec: &av_iface::NewCitySpec) -> Option<Rc<dyn PersistDBSegment>> {
    spec.obliterated_segment.borrow().clone()
}

/// Creates a flora occupant, reads its state from the stream, and returns it, or None when the read fails its occupant interface. The stream is accessed as an `IStream`, obtained by querying the DB segment stream (the same underlying object).
fn load_flora_occupant(s: &Rc<dyn DBSegmentIStreamInterface>) -> Option<Rc<dyn OccupantInterface>> {
    let occ = crate::flora_occupant::FloraOccupant::new();
    let is = s.clone().as_istream().expect("the segment stream is an input stream");
    if !Serializable::read(&*occ, &*is) {
        return None;
    }
    Some(occ as Rc<dyn OccupantInterface>)
}

/// Reads an unsigned 8-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads an unsigned 16-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u16_checked(s: &dyn IStream) -> Result<u16, LoadError> {
    let mut v = 0u16;
    if s.get_uint16(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a 32-bit float, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_f32_checked(s: &dyn IStream) -> Result<f32, LoadError> {
    let mut v = 0f32;
    if s.get_float32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Plain-data core of [`FloraSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct FloraState {
    /// Whether init has been done.
    pub init_done: u8,
    /// Whether flora is enabled. Seeding is on when the city is not established or the flag after
    /// it is set. Two more flags follow.
    pub flora_enabled: u8,
    pub seeding_enabled: u8,
    pub seeding_cheat: u8,
    pub preserve_flora: u8,
    /// The city size, x then z.
    pub city_size_x: f32,
    pub city_size_z: f32,
    /// The cell counts, x then z.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// The simulator's day, as set by `DoMessage`.
    pub sim_day: u32,
    /// Months per pass of the cells.
    pub months_per_pass: u32,
    /// Cells per month.
    pub cells_per_month: u32,
    /// Seeds per month.
    pub seeds_per_month: u32,
    pub byte_74: u8,
    /// A random iterator over the cells.
    pub iterator: RandomIterator,
    /// A random number generator, created with -1.
    pub random: Random,
    /// Elevation scale used by `GetElevationIndex`.
    pub elevation_scale: f32,
    /// The day fraction, the burnt flora still to remove, the days per day, and the removals per
    /// day.
    pub day_fraction: f32,
    pub burnt_to_remove: f32,
    pub days_per_day: f32,
    pub removals_per_day: f32,
}

impl FloraState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            init_done: 0,
            flora_enabled: 1,
            seeding_enabled: 1,
            seeding_cheat: 0,
            preserve_flora: 0,
            city_size_x: 1.0,
            city_size_z: 1.0,
            cell_count_x: 1,
            cell_count_z: 1,
            sim_day: 0,
            months_per_pass: 6,
            cells_per_month: 1,
            seeds_per_month: 5,
            byte_74: 0,
            iterator: RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..Default::default() },
            random: Random::new(u32::MAX),
            elevation_scale: f32::from_bits(0x3da3_d70a),
            day_fraction: 0.0,
            burnt_to_remove: 0.0,
            // Starts at 1.0.
            days_per_day: 1.0,
            removals_per_day: 4.0,
        }
    }
}

/// FloraSimulator (sizeof 0x100).
pub struct FloraSimulator {
    /// Self handle: `target`, `post_flora_types_updated_message` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Reference count, changed by `AddRef` and Release.
    pub ref_count: framework::refcount::RefCount,
    /// Smart pointer to the occupant manager service.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// Smart pointer to the weather simulator.
    pub weather_sim: RefCell<Option<Rc<dyn WeatherSimulatorInterface>>>,
    /// Smart pointer to the simulator.
    pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
    /// Smart pointer to the terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// Smart pointer to the lot manager.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The flora blocking occupant filter.
    pub blocking_filter: RefCell<Option<Rc<FloraBlockingOccupantFilter>>>,
    /// A list of the burnt flora occupants.
    pub burnt: RefCell<BurntList>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<FloraState>,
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

impl FloraSimulator {
    state_accessors! {
        init_done, set_init_done: u8;
        flora_enabled, set_flora_enabled: u8;
        seeding_enabled, set_seeding_enabled: u8;
        seeding_cheat, set_seeding_cheat: u8;
        preserve_flora, set_preserve_flora: u8;
        city_size_x, set_city_size_x: f32;
        city_size_z, set_city_size_z: f32;
        cell_count_x, set_cell_count_x: i32;
        cell_count_z, set_cell_count_z: i32;
        sim_day, set_sim_day: u32;
        months_per_pass, set_months_per_pass: u32;
        cells_per_month, set_cells_per_month: u32;
        seeds_per_month, set_seeds_per_month: u32;
        byte_74, set_byte_74: u8;
        elevation_scale, set_elevation_scale: f32;
        day_fraction, set_day_fraction: f32;
        burnt_to_remove, set_burnt_to_remove: f32;
        days_per_day, set_days_per_day: f32;
        removals_per_day, set_removals_per_day: f32;
    }
}

impl FloraSimulator {
    /// Starts with null pointers, both flags set, a 1x1 size with 1x1 cells, fields `0x68`=6, `0x6c`=1, `0x70`=5, the iterator at state 1, mode 1, +2 1, step 1, a random source seeded with -1, `0xd0`=0.08, an empty list, and `0xfc`=4.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            occupant_manager: RefCell::new(None),
            weather_sim: RefCell::new(None),
            simulator: RefCell::new(None),
            terrain: RefCell::new(None),
            lot_manager: RefCell::new(None),
            blocking_filter: RefCell::new(None),
            burnt: RefCell::new(BurntList::default()),
            st: RefCell::new(FloraState::new()),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4FloraSimulator alive") as TargetRef
    }

    fn occupant_manager(&self) -> Rc<dyn OccupantManagerInterface> {
        self.occupant_manager.borrow().clone().expect("+0x20 occupant manager (the original does not test)")
    }

    /// Runs once. Registers `static_shutdown` with the application's shutdown hook, then loads all standard flora types using the simulator passed in. Returns true.
    pub fn static_init(&self) -> bool {
        if STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|b| b.set(true));
        ctx().sc4().register_shutdown_callback_function(
            Some(Self::static_shutdown as fn(*mut c_void) -> bool),
            std::ptr::null_mut(),
        );
        self.load_all_standard_flora_types();
        true
    }

    /// Runs once: releases every static flora data entry in key order, empties the map, and clears the flora type array. Returns true.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|b| b.set(false));
        let all: Vec<Rc<StaticFloraData>> = STATIC_FLORA_DATA_MAP.with(|m| m.borrow().values().cloned().collect());
        for d in &all {
            d.release();
        }
        STATIC_FLORA_DATA_MAP.with(|m| m.borrow_mut().clear());
        THREAD_STATE.with(|tls| tls.flora_type_array.borrow_mut().clear());
        true
    }

    /// Callback for enumerating resource keys: fetches the resource through the resource manager and obtains its property-holder interface. If its exemplar type (property `0x10`) is 15, passes it to the simulator's `add_static_flora_data`. The exemplar is released afterwards.
    pub fn add_static_flora_data_static(key: &PersistResourceKey, sim: &FloraSimulator) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test)");
        let Some(any) = rm.get_resource(key, IID_RES_EXEMPLAR_QI) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not tested)");
        let mut t = 0u32;
        if prop_u32(&*h, 0x10, &mut t) && t == 15 {
            sim.add_static_flora_data_from_exemplar(key, Some(&ex));
        }
    }

    /// If the message service is present, posts a standard message of type `0x87a6277f` with this simulator as both its void and interface pointers, and Data2 set to the number of static flora data entries. Posted with flag 0.
    pub fn post_flora_types_updated_message(&self) {
        let Some(ms2) = flora_sl_ms2() else { return };
        let count = STATIC_FLORA_DATA_MAP.with(|m| m.borrow().len()) as u64;
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn FloraSimulatorInterface>);
        ms2.post(
            &msg::FloraTypesUpdated { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator, count },
            false,
        );
    }

    /// If the resource manager is present, passes every resource key of type `0x6534284a` through `add_static_flora_data_static`, then posts the flora-types-updated message.
    pub fn load_all_standard_flora_types(&self) {
        if let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots()
            && let Some(keys) = rm.get_available_resource_list_for_type(0x6534_284a)
        {
            for k in &keys {
                Self::add_static_flora_data_static(k, self);
            }
        }
        self.post_flora_types_updated_message();
    }

    /// Zeroes the leading fields, sets the 16 default floats, and fills the table with 153 (0.6 * 255) where both indices are in 5..=12, and 0 elsewhere. The trailing field is zeroed.
    pub fn make_default_static_flora_data(d: &mut StaticFloraData) {
        d.flora_type = 0;
        d.dword_4 = 0;
        d.seed_type.set(0);
        d.elevation_inverted = 0;
        d.maturity_age = 730.0;
        d.seeding_start_age = 730.0;
        d.seeding_interval = 365.0;
        d.seeds_per_seeding = 2.0;
        d.seeding_radius = 128.0;
        d.max_age_24 = 1460.0;
        d.max_age_28 = 1560.0;
        d.float_2c = 0.5;
        d.min_propagation_score = 0.3;
        d.seeding_probability = 0.5;
        d.float_38 = 1.0;
        d.float_3c = 4.0;
        d.float_40 = 3.0;
        d.float_44 = 3.0;
        d.float_48 = 0.0;
        d.float_4c = 0.0;
        for i in 0..16u32 {
            for j in 0..16u32 {
                let ok = (i.wrapping_sub(5) | j.wrapping_sub(5)) < 8;
                d.table[i as usize][j as usize] = if ok { 0x99 } else { 0 };
            }
        }
        d.dword_150 = 0;
    }

    /// Reads the tunable values from the exemplar looked up through the resource manager, and does nothing when none is found.
    /// Sets the reciprocal tunables, two integer values, and a third reciprocal, then derives cells and seeds per month from the city size. The exemplar is released afterwards.
    pub fn read_simulator_tunable_values(&self) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test)");
        let Some(any) = rm.get_resource(&FLORA_TUNABLES_KEY, IID_RES_EXEMPLAR_QI) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not tested)");
        let h: &dyn PropertyHolderInterface = &*h;
        // The local float is not initialized in the original; it is only read after a success.
        let mut v = 0.0f32;
        if prop_f32(h, 0xc9db_dd00, &mut v) {
            self.set_days_per_day(1.0 / v);
        }
        let mut x = self.removals_per_day();
        prop_f32(h, 0xc9db_dd01, &mut x);
        self.set_removals_per_day(x);
        let mut i = self.months_per_pass().cast_signed();
        prop_i32(h, 0x8761_abd0, &mut i);
        self.set_months_per_pass(i.cast_unsigned());
        let mut i = self.seeds_per_month().cast_signed();
        prop_i32(h, 0x0854_89c7, &mut i);
        self.set_seeds_per_month(i.cast_unsigned());
        if prop_f32(h, 0xc9db_dd02, &mut v) {
            self.set_elevation_scale(16.0 / v);
        }
        self.set_cells_per_month(cells_per_month(self.cell_count_x(), self.cell_count_z(), self.months_per_pass()));
        self.set_seeds_per_month(seeds_per_month(self.seeds_per_month(), self.city_size_x(), self.city_size_z()));
    }

    /// Reads the obliterated-flora count from its stream (0 when the stream does not open).
    /// Without an occupant manager this returns false; with a count of 0 it returns true. Otherwise each indexed occupant is read from its stream when open, initialised, and inserted into the occupant manager. Returns true.
    pub fn load_obliterated(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let mut count = 0u32;
        {
            let s = AutoLoadStream::new(seg, OBLITERATED_TYPE, OBLITERATED_COUNT_GROUP, 1);
            if s.is_open() {
                s.stream.as_ref().expect("open stream").get_uint32(&mut count);
            }
        }
        let Some(om) = self.occupant_manager.borrow().clone() else { return false };
        if count == 0 {
            return true;
        }
        // The count comes from the save: bound it so a corrupt value cannot spin for billions of lookups.
        let count = count.min(MAX_OBLITERATED_FLORA);
        let mut i = 0u32;
        loop {
            let s = AutoLoadStream::new(seg, OBLITERATED_TYPE, OBLITERATED_OCCUPANT_GROUP, i);
            if s.is_open() {
                if let Some(occ) = load_flora_occupant(s.stream.as_ref().expect("open stream")) {
                    occ.init();
                    om.insert_occupant(Some(&occ), 0);
                }
            }
            drop(s);
            i += 1;
            if i >= count {
                break;
            }
        }
        true
    }

    /// Runs once. Performs static initialisation and, when the message service is present, registers seven notifications and the `PlaceFlora` command.
    /// Creates the simulator agent (two agents, frequencies 4 and 6, priority 3), and acquires the occupant manager, weather (which may be null), terrain and lot manager when they are unset. Creates a new blocking filter.
    /// When the city is present, sets its sizes, cell counts and seeds per month. If the iteration flag is clear, resets the iterator over the 2x2 blocks of cells.
    /// Inserts the default static flora data under key 0 when absent, then reads the tunable values. Sets a flag to whether the city is not yet established, OR'd with a second flag, and registers the cheat code.
    /// Loads obliterated flora from the new-city segment when there is one. Returns true.
    pub fn init(&self) -> bool {
        if self.init_done() != 0 {
            return true;
        }
        self.set_init_done(1);
        self.static_init();
        if let Some(ms2) = flora_sl_ms2() {
            let t = self.target();
            FLORA_MESSAGES_INIT.add(&*ms2, &t);
            command_server_register_place_flora();
        }
        if self.simulator.borrow().is_none() {
            let sim = ctx().simulator();
            *self.simulator.borrow_mut() = Some(sim.clone());
            let name = EngineString::from_str("cSC4FloraSimulator");
            let t = self.target();
            sim.add_agent(Some(&t), 4, &name, 3);
            sim.add_agent(Some(&t), 6, &name, 3);
        }
        if self.occupant_manager.borrow().is_none() {
            let om = ctx().occupant_manager();
            *self.occupant_manager.borrow_mut() = Some(om);
        }
        if self.weather_sim.borrow().is_none() {
            *self.weather_sim.borrow_mut() = ctx().try_weather_sim();
        }
        if self.terrain.borrow().is_none() {
            let t = ctx().terrain();
            *self.terrain.borrow_mut() = Some(t);
        }
        if self.lot_manager.borrow().is_none() {
            let l = ctx().lot_manager();
            *self.lot_manager.borrow_mut() = Some(l);
        }
        if self.blocking_filter.borrow().is_none() {
            let f = FloraBlockingOccupantFilter::new();
            *self.blocking_filter.borrow_mut() = Some(f);
        }
        let city = ctx().try_city();
        if let Some(c) = &city {
            self.set_city_size_x(c.size_x());
            self.set_city_size_z(c.size_z());
            self.set_cell_count_x(c.cell_count_x());
            self.set_cell_count_z(c.cell_count_z());
            self.set_cells_per_month(cells_per_month(self.cell_count_x(), self.cell_count_z(), self.months_per_pass()));
        }
        if self.byte_74() == 0 {
            let cx = self.cell_count_x();
            let cz = self.cell_count_z();
            let mut st = self.st.borrow_mut();
            let it = &mut st.iterator;
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = if cx <= 1 { 0 } else { cx / 2 - 1 };
            it.rect.bottom = if cz <= 1 { 0 } else { cz / 2 - 1 };
            it.state = 1;
            if it.flags != 0 {
                it.flags = 0;
                it.state = 1;
            }
            it.reset(true);
        }
        let mut d = StaticFloraData::new();
        Self::make_default_static_flora_data(&mut d);
        let key = d.flora_type;
        // Key already there: the original leaks the new one; here it drops.
        STATIC_FLORA_DATA_MAP.with(|m| {
            m.borrow_mut().entry(key).or_insert_with(|| Rc::new(d));
        });
        self.read_simulator_tunable_values();
        let established = city.as_ref().expect("SL::spCity (the original does not test here)").get_established();
        self.set_seeding_enabled(u8::from(!established) | u8::from(self.seeding_cheat() != 0));
        if ctx().try_ccm().is_some() {
            ccm_register_make_flora_available(&self.target());
        }
        let spec = ctx().sc4().get_new_city_specification();
        if let Some(seg) = new_city_spec_obliterated_segment(&spec) {
            self.load_obliterated(Some(&seg));
        }
        true
    }

    /// Runs once. If the burnt list is non-empty, hands it to the occupant manager's release-list call.
    /// Removes the cheat code, releases and clears the filter, lot manager, terrain, occupant manager and weather, and removes the simulator agent and releases it. With the message service, removes the notifications and unregisters the `PlaceFlora` command. Returns true.
    pub fn shutdown(&self) -> bool {
        if self.init_done() == 0 {
            return true;
        }
        self.set_init_done(0);
        if !self.burnt.borrow().is_empty() {
            let om = self.occupant_manager();
            let mut list: Vec<Rc<dyn OccupantInterface>> =
                self.burnt.borrow_mut().take_all().into_iter().flatten().collect();
            om.release_occupant_list(&mut list);
            self.burnt.borrow_mut().extend(list.into_iter().map(Some));
        }
        if ctx().try_ccm().is_some() {
            ccm_unregister_make_flora_available(&self.target());
        }
        drop(self.blocking_filter.borrow_mut().take());
        *self.lot_manager.borrow_mut() = None;
        *self.terrain.borrow_mut() = None;
        *self.occupant_manager.borrow_mut() = None;
        *self.weather_sim.borrow_mut() = None;
        let sim = self.simulator.borrow_mut().take();
        if let Some(sim) = sim {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        let Some(ms2) = flora_sl_ms2() else { return true };
        let t = self.target();
        FLORA_MESSAGES_SHUTDOWN.remove(&*ms2, &t);
        command_server_unregister_place_flora();
        true
    }

    /// Writes format version 2 as a 16-bit value, then the four flags as 8-bit booleans, the sizes, cell counts, float fields, iterator, random generator, burnt list, and two trailing fields. Returns false if the stream reports an error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        s.set_uint8(self.flora_enabled());
        s.set_uint8(self.seeding_enabled());
        s.set_uint8(self.seeding_cheat());
        s.set_uint8(self.preserve_flora());
        s.set_float32(self.city_size_x());
        s.set_float32(self.city_size_z());
        s.set_sint32(self.cell_count_x());
        s.set_sint32(self.cell_count_z());
        s.set_uint32(self.sim_day());
        s.set_uint32(self.months_per_pass());
        s.set_uint32(self.cells_per_month());
        s.set_uint32(self.seeds_per_month());
        s.set_uint8(self.byte_74());
        write_random_iterator(s, &self.st.borrow().iterator);
        write_rz_random(s, &self.st.borrow().random);
        write_occupant_list(s, self.burnt.borrow_mut().as_slice());
        s.set_float32(self.day_fraction());
        s.set_float32(self.burnt_to_remove());
        !s.get_error()
    }

    /// Reads the 16-bit version, which must be 2 (otherwise returns false), then reads the fields in the same order as write. Booleans are read as 8-bit values, nonzero meaning true. Returns false if the stream reports an error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let version = read_u16_checked(s)?;
        if version != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        self.set_flora_enabled(u8::from(read_u8_checked(s)? != 0));
        self.set_seeding_enabled(u8::from(read_u8_checked(s)? != 0));
        self.set_seeding_cheat(u8::from(read_u8_checked(s)? != 0));
        self.set_preserve_flora(u8::from(read_u8_checked(s)? != 0));
        self.set_city_size_x(read_f32_checked(s)?);
        self.set_city_size_z(read_f32_checked(s)?);
        self.set_cell_count_x(read_i32_checked(s)?);
        self.set_cell_count_z(read_i32_checked(s)?);
        self.set_sim_day(read_u32_checked(s)?);
        self.set_months_per_pass(read_u32_checked(s)?);
        self.set_cells_per_month(read_u32_checked(s)?);
        self.set_seeds_per_month(read_u32_checked(s)?);
        self.set_byte_74(read_u8_checked(s)?);
        if !read_random_iterator(s, &mut self.st.borrow_mut().iterator) {
            return Err(LoadError::StreamError);
        }
        read_rz_random(s, &mut self.st.borrow_mut().random);
        let mut burnt = Vec::new();
        let read = read_occupant_list(s, &mut burnt);
        self.burnt.borrow_mut().replace_all(burnt);
        if !read {
            return Err(LoadError::StreamError);
        }
        self.set_day_fraction(read_f32_checked(s)?);
        self.set_burnt_to_remove(read_f32_checked(s)?);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Removes up to n burnt flora: while the burnt list has entries, pops the front one and removes it from the occupant manager, releasing it.
    pub fn remove_burnt_flora(&self, n: i32) {
        let mut n = n;
        while n != 0 {
            if self.burnt.borrow().is_empty() {
                return;
            }
            n = n.wrapping_sub(1);
            let occ = self.burnt.borrow_mut().pop_front().flatten();
            self.occupant_manager().remove_occupant(occ.as_ref(), true, 0);
            drop(occ);
        }
    }

    /// Adds the daily increment to the accumulator. When it reaches 1, drops it by 1 and adds a second increment to the next accumulator.
    /// If that accumulator is at least 1, its whole part is taken out and that many burnt flora are removed.
    pub fn do_daily_simulation(&self) {
        let a = self.days_per_day() + self.day_fraction();
        self.set_day_fraction(a);
        let v = if a >= 1.0 {
            self.set_day_fraction(a + -1.0);
            let b = self.removals_per_day() + self.burnt_to_remove();
            self.set_burnt_to_remove(b);
            b
        } else {
            self.burnt_to_remove()
        };
        if !(v >= 1.0) {
            return;
        }
        let n = floor_magic(v);
        self.set_burnt_to_remove(v - n.to_f32_lossy());
        self.remove_burnt_flora(n);
    }

    /// Returns the elevation index for (x, z), computed from the terrain's altitude there and the sea level, with the flag passed through.
    pub fn get_elevation_index(&self, x: f32, z: f32, inverted: bool) -> i32 {
        let t = self.terrain.borrow().clone().expect("+0x38 terrain (the original does not test)");
        let sea = t.get_sea_level();
        let alt = t.get_altitude(x, z);
        elevation_index(sea, alt, self.elevation_scale(), inverted)
    }

    /// Returns 0 for unknown types. Otherwise gets the moisture type at (x, z) from the weather, computes the elevation index, and returns the table byte at [elevation][moisture] divided by 255.
    /// Moisture types outside 0..=15 index past the table row and panic.
    pub fn get_propagation_score_for_flora(&self, t: u32, x: f32, z: f32) -> f32 {
        let Some(d) = static_flora_data(t) else { return 0.0 };
        let w = self.weather_sim.borrow().clone().expect("+0x28 weather (the original does not test)");
        let m = w.get_moisture_type(x, z);
        let e = self.get_elevation_index(x, z, d.elevation_inverted != 0);
        let i = i64::from(e) * 16 + i64::from(m);
        let b = d.table.as_flattened()[usize::try_from(i).expect("score index (the original reads out of the table)")];
        (i32::from(b).to_f32_lossy()) * f32::from_bits(0x3b80_8081)
    }

    /// Drops a seed of type t at (x, z). Returns false when the location is not OK for new flora, or when the propagation score is below the type's threshold.
    /// Otherwise draws a uniform random r and plants a new occupant at (x, 0, z), returning true when (1 - threshold) * scale > (score - threshold) * r.
    pub fn drop_seed(&self, t: u32, x: f32, z: f32) -> bool {
        if !self.location_is_ok_for_new_flora(t, x, z, None) {
            return false;
        }
        let d = static_flora_data(t);
        let score = self.get_propagation_score_for_flora(t, x, z);
        let d = d.expect("static flora data of the type (the original reads +0x30 of null)");
        let f30 = d.min_propagation_score;
        if !(score >= f30) {
            return false;
        }
        let a = 1.0f32 - f30;
        let r = self.st.borrow_mut().random.random_double_uniform();
        let b = f64::from(score - f30) * r;
        let c = f64::from(a * d.seeding_probability);
        if !(c > b) {
            return false;
        }
        let mut pos = [x, 0.0, z];
        self.add_new_flora_occupant_at(t, &mut pos, false);
        true
    }

    /// Simulates one existing flora occupant. Its age is the current sim date minus its birth date. Unknown types do nothing.
    /// A state above 2, or an age past either maximum, reborns it: birth set to now, state 0, and the state-change message sent.
    /// Otherwise the new state is 2, 1 or 0 depending on the score at its position against the type's limits. Seeding is skipped when the seeding flag is off and the state is 2. A score below the type's minimum sets state 4 with no seeding.
    /// A changed state is applied: states 1 and 2 send the state-change message, states 0 and 4 remove the occupant.
    /// When seeding is enabled and the sim day passes the last seeding date plus 24, it makes the seed count of two random offsets within 32 of x and z, drops a seed of the type inside the city, and records the seeding date.
    pub fn simulate_existing_flora_occupant(&self, flora: &dyn FloraOccupantInterface) {
        let now = self.sim_day();
        let birth = flora.get_birth_date().cast_unsigned();
        let t = flora.get_flora_type().cast_unsigned();
        let d = static_flora_data(t);
        let state = flora.get_state();
        let Some(d) = d else { return };
        let age = now.wrapping_sub(birth).to_f32_lossy();
        if state > 2 || age >= d.max_age_28 || age >= d.max_age_24 {
            flora.set_birth_date(self.sim_day());
            flora.set_state(0);
            flora.as_occupant().expect("AsOccupant").post_occupant_message(MSG_FLORA_OCCUPANT_STATE, 0);
            return;
        }
        let half = 0.5f32 * d.maturity_age;
        let mut new_state: i32 = if age >= d.maturity_age { 2 } else { i32::from(age >= half) };
        // AddRef here and Release on every return below: the caller's Rc covers it.
        let mut pos = [0.0f32; 3];
        flora.as_occupant().expect("AsOccupant").get_position(&mut pos);
        let score = self.get_propagation_score_for_flora(t, pos[0], pos[2]);
        let mut f51 = self.seeding_enabled();
        let mut no_seed = true;
        if f51 == 0 && d.flags & 2 != 0 {
        } else if d.min_propagation_score > score {
            new_state = 4;
        } else if age >= d.seeding_start_age {
            no_seed = false;
        }
        if state != new_state {
            let mut lo = [0.0f32; 3];
            let mut hi = [0.0f32; 3];
            flora.as_occupant().expect("AsOccupant").get_bounding_box(&mut lo, &mut hi);
            flora.set_state(new_state);
            if (new_state.cast_unsigned()).wrapping_sub(1) < 2 {
                flora.as_occupant().expect("AsOccupant").post_occupant_message(MSG_FLORA_OCCUPANT_STATE, 0);
            } else if new_state != 3 {
                let om = self.occupant_manager();
                let o = flora.as_occupant();
                om.remove_occupant(o.as_ref(), true, 0);
            }
            f51 = self.seeding_enabled();
        }
        if no_seed || f51 == 0 {
            return;
        }
        let sim = self.simulator.borrow().clone().expect("+0x30 simulator (the original does not test)");
        let day = sim.get_sim_date_number().cast_unsigned();
        let last = flora.get_last_seeding_date().cast_unsigned();
        if !((day.to_f32_lossy()) > (last.to_f32_lossy()) + d.seeding_interval) {
            return;
        }
        let bits = (d.seeds_per_seeding + 12_582_912.0f32).to_bits().cast_signed();
        if bits < 0x4b40_0001 {
            return;
        }
        let seed_type = d.seed_type.get();
        let mut n = bits.wrapping_add(0xb4c0_0000u32.cast_signed());
        loop {
            let r = d.seeding_radius;
            let fx = self
                .st
                .borrow_mut()
                .random
                .random_double_range_uniform(f64::from(pos[0] - r), f64::from(pos[0] + r))
                .to_f32_lossy();
            let r = d.seeding_radius;
            let rz =
                self.st.borrow_mut().random.random_double_range_uniform(f64::from(pos[2] - r), f64::from(pos[2] + r));
            if fx >= 0.0 {
                let fz = rz.to_f32_lossy();
                if fz >= 0.0 && self.city_size_x() > fx && self.city_size_z() > fz {
                    self.drop_seed(seed_type, fx, fz);
                }
            }
            flora.set_last_seeding_date(day);
            n = n.wrapping_sub(1);
            if n == 0 {
                break;
            }
        }
    }

    /// Yields the next cell of the iteration, or None once the pass is over.
    fn next_cell(&self) -> Option<(i32, i32)> {
        let mut st = self.st.borrow_mut();
        let it = &mut st.iterator;
        if it.valid != 2 {
            if it.flags == 0 {
                let n = it.cells.len().trunc::<i32>();
                let i = it.counter_30;
                if i >= 0 && i < n {
                    it.counter_30 = i + 1;
                    let c = it.cells[i.wrap::<usize>()];
                    let x = i32::from(c >> 8);
                    let z = i32::from(c & 0xff);
                    if i + 1 == n {
                        it.valid = 2;
                    }
                    return Some((x, z));
                }
            } else {
                let n = it.modulus;
                let i = it.counter_30;
                it.counter_30 = i.wrapping_add(1);
                let left = it.rect.left;
                let w = 1i32.wrapping_sub(left).wrapping_add(it.rect.right);
                // A corrupt iterator without a positive modulus or width ends the pass.
                if n <= 0 || w <= 0 {
                    it.valid = 2;
                    return None;
                }
                if i < n {
                    let idx = it.current.wrapping_add(it.step) % n;
                    it.current = idx;
                    let x = (idx % w).wrapping_add(left);
                    let z = (idx / w).wrapping_add(it.rect.top);
                    if i.wrapping_add(1) == n {
                        it.valid = 2;
                    }
                    return Some((x, z));
                }
            }
            it.valid = 2;
        }
        None
    }

    /// Does nothing unless flora is enabled. Advances the cell iterator by the configured count; a finished pass resets it without counting.
    /// For the flora occupants on the 2x2 standard cells of each visited cell, flags them and simulates them.
    /// Then, when seeding is on and terrain is initialised, makes the configured number of seed attempts. Each picks a random flora type and, unless that type is flagged, a random position in the city, and drops a seed there. Flagged types draw again without counting.
    pub fn do_monthly_simulation(&self) {
        if self.flora_enabled() == 0 {
            return;
        }
        let mut cells_left = self.cells_per_month();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if cells_left != 0 {
            let mut just_reset = false;
            loop {
                let Some((x, z)) = self.next_cell() else {
                    // A pass that still yields nothing right after a reset can never produce a cell.
                    if just_reset {
                        break;
                    }
                    just_reset = true;
                    self.st.borrow_mut().iterator.reset(true);
                    continue;
                };
                just_reset = false;
                let p0 = [x.wrapping_mul(2), z.wrapping_mul(2)];
                let p1 = [x.wrapping_mul(2).wrapping_add(1), z.wrapping_mul(2).wrapping_add(1)];
                self.occupant_manager().get_occupants_by_standard_city_cells(
                    &mut list,
                    Some(&p0),
                    Some(&p1),
                    OCCUPANT_TYPE_FLORA,
                    u32::MAX,
                );
                for occ in list.drain(..) {
                    if occ.is_flag_set(1)
                        && let Some(f) = qi_flora_occupant(&*occ)
                    {
                        self.simulate_existing_flora_occupant(&*f);
                    }
                }
                cells_left -= 1;
                if cells_left == 0 {
                    break;
                }
            }
        }
        let terrain = self.terrain.borrow().clone();
        let Some(terrain) = terrain else { return };
        if self.seeding_enabled() == 0 {
            return;
        }
        if !terrain.is_initialized() {
            return;
        }
        let mut seeds_left = self.seeds_per_month().min(MAX_SEEDS_PER_MONTH);
        // Draws of flagged types do not count, so the attempts are bounded as well.
        let mut tries = seeds_left.saturating_mul(16);
        while seeds_left != 0 && tries != 0 {
            tries -= 1;
            let count = THREAD_STATE.with(|tls| tls.flora_type_array.borrow().len()).trunc::<u32>();
            if count == 0 {
                return;
            }
            let idx = self.st.borrow_mut().random.random_uint32_uniform(count);
            let t = THREAD_STATE.with(|tls| tls.flora_type_array.borrow()[idx as usize]);
            let d = static_flora_data_lower_bound(t);
            if d.flags & 1 == 0 {
                // The size is read first: the state must not be borrowed while the accessor runs.
                let max_x = cvttss2si64(self.city_size_x()).trunc::<u32>();
                let x = self.st.borrow_mut().random.random_uint32_uniform(max_x);
                let max_z = cvttss2si64(self.city_size_z()).trunc::<u32>();
                let z = self.st.borrow_mut().random.random_uint32_uniform(max_z);
                self.drop_seed(t, x.to_f32_lossy(), z.to_f32_lossy());
                seeds_left -= 1;
            }
        }
    }

    /// When a building or a network the blocking filter includes is inserted, demolishes the flora inside its bounding box. The box is widened by a margin of 2 for buildings and 0 for networks.
    /// The y range runs from -margin up to 2130706431 plus margin.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>, t: u32) {
        let mut margin = if t == OCCUPANT_TYPE_BUILDING { 2.0 } else { 0.0f32 };
        if t == OCCUPANT_TYPE_NETWORK_INSERTED {
            let f = self.blocking_filter.borrow().clone().expect("+0x48 filter (the original does not test)");
            let inc = f.is_occupant_included(Some(occ));
            if inc {
                margin = 0.0;
            }
            if t != OCCUPANT_TYPE_BUILDING && !inc {
                return;
            }
        } else if t != OCCUPANT_TYPE_BUILDING {
            return;
        }
        let mut lo = [1.0f32, 1.0, 1.0];
        let mut hi = [0.0f32; 3];
        occ.get_bounding_box(&mut lo, &mut hi);
        let lo2 = [lo[0] - margin, 0.0 - margin, lo[2] - margin];
        let hi2 = [hi[0] + margin, f32::from_bits(0x7eff_ffff) + margin, margin + hi[2]];
        self.demolish_flora_in_bounding_box(&lo2, &hi2, 0);
    }

    /// A flora occupant leaving the city while it is in the burnt list is removed from that list and released. Reference counting around the search nets out.
    pub fn do_occupant_removed(&self, occ: Option<&Rc<dyn OccupantInterface>>, t: u32) {
        if t != OCCUPANT_TYPE_FLORA || self.burnt.borrow().is_empty() {
            return;
        }
        let removed = self.burnt.borrow_mut().remove_first(occ);
        drop(removed);
    }

    /// Adjusts a flora occupant's height after a terrain change. The target is the lot-savvy altitude at its position, or sea level when that is below sea and the type's flag is clear.
    /// If the occupant is 0.001 or more away from the target, its position is updated and it is moved.
    pub fn adjust_flora_position_from_terrain_change(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        flora: &dyn FloraOccupantInterface,
    ) {
        let terrain = self.terrain.borrow().clone().expect("+0x38 terrain (the original does not test)");
        let sea = terrain.get_sea_level();
        let t = flora.get_flora_type().cast_unsigned();
        let d = static_flora_data(t);
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let lm = self.lot_manager.borrow().clone().expect("+0x40 lot manager (the original does not test)");
        let alt = lm.get_lot_savvy_terrain_altitude(pos[0], pos[2], None);
        let d = d.expect("static flora data of the type (the original reads +0xc of null)");
        let y = if alt < sea && d.elevation_inverted == 0 { sea } else { alt };
        let diff = (y - pos[1]).abs();
        if diff >= 0.001 {
            pos[1] = y;
            occ.set_position(&pos);
            self.occupant_manager().move_occupant(Some(occ), true);
        }
    }

    /// Handles a terrain altitude change over a rect. For each flora occupant on the rect's standard cells: if its altitude is within 0.001 of the lot altitude, or a second flag is set, its position is adjusted. Otherwise it is removed.
    pub fn do_terrain_altitude_change(&self, rect: &GridRect<i32>) {
        let om = self.occupant_manager();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&[rect.x1, rect.y1]),
            Some(&[rect.x2, rect.y2]),
            OCCUPANT_TYPE_FLORA,
            u32::MAX,
        ) {
            return;
        }
        for occ in list.drain(..) {
            let Some(fl) = qi_flora_occupant(&*occ) else { continue };
            let mut pos = [0.0f32; 3];
            fl.as_occupant().expect("AsOccupant").get_position(&mut pos);
            let lm = self.lot_manager.borrow().clone().expect("+0x40 lot manager (the original does not test)");
            let alt = lm.get_lot_savvy_terrain_altitude(pos[0], pos[2], None);
            if self.preserve_flora() == 0 {
                if (alt - pos[1]).abs() < 0.001 {
                    self.adjust_flora_position_from_terrain_change(&occ, &*fl);
                } else {
                    let o = fl.as_occupant();
                    self.occupant_manager().remove_occupant(o.as_ref(), true, 0);
                }
            } else {
                self.adjust_flora_position_from_terrain_change(&occ, &*fl);
            }
        }
    }

    /// Sets the flora-enabled flag. Turning it off demolishes every flora occupant in the city. Nothing happens when the value is unchanged.
    pub fn enable_flora(&self, on: bool) {
        if self.flora_enabled() == u8::from(on) {
            return;
        }
        self.set_flora_enabled(u8::from(on));
        if on {
            return;
        }
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !self.occupant_manager().get_occupants_by_standard_city_cells(
            &mut list,
            None,
            None,
            OCCUPANT_TYPE_FLORA,
            u32::MAX,
        ) {
            return;
        }
        for occ in list.drain(..) {
            self.demolish_flora_occupant(Some(&occ), 0);
        }
    }
}

// The flora simulator: sheet R-O0-03b. AddRef/Release, DoMessage and the flora simulator interface
// methods (static flora data, the family map, the cluster chain, the placement check, the
// demolitions, AddNewFloraOccupant). The new flora occupant created by AddNewFloraOccupant is in
// flora_occupant.rs (new_flora_occupant).
//
// Unlike the original game, the static maps hold `Rc`s: DoMessage's reload frees the nodes without
// releasing them, while the Rcs drop here. Unlike the original game, the command line is the cheat
// text split at whitespace, as in sc424_hour_clock.rs (quotes are not grouped), and an argument
// past argc reads as an empty string.

use ::av_lib::geometry_utilities::GeometryUtilities;
use framework::libcxx::UnorderedSet;

/// CheatCodeManager's cheat message: Data1 the cheat id, the text in the message string.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// The agent messages of Init's `AddAgent` (frequencies 4 and 6): `DoDailySimulation`, and
/// `DoMonthlySimulation` with Data1 (the simulator's day) into `sim_day`.
pub const MSG_AGENT_DAILY: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_AGENT_MONTHLY: u32 = <msg::GraphsView as MessageId>::ID;
/// The occupant manager's notifications (Void1 the occupant, Data3 its type).
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// 0x26d31ec5 sets `seeding_enabled`; 0x26d31ec4 sets it back to `seeding_cheat`.
pub const MSG_SEEDING_ON: u32 = <msg::SeedingOn as MessageId>::ID;
pub const MSG_SEEDING_RESET: u32 = <msg::AdvisorSystemB as MessageId>::ID;
/// Terrain altitude change: Data1 = x1 << 16 | x2, Data2 = z1 << 16 | z2 (x1, z1 one-based).
pub const MSG_TERRAIN_ALTITUDE_CHANGED: u32 = <msg::TerrainEditA as MessageId>::ID;
/// The reload notification (Data2 = the exemplar instance); the cheat case falls into it.
pub const MSG_RELOAD: u32 = <msg::ExemplarChanged as MessageId>::ID;

/// The tunables exemplar's instance (`FLORA_TUNABLES_KEY`).
const FLORA_TUNABLES_INSTANCE: u32 = 0x1a2f_db6a;
/// The property (`HasProperty` on the occupant's holder) that makes `DoMessage` skip an occupant
/// notification.
const PROP_IGNORE_OCCUPANT: u32 = 0x0292_44db;
/// `KillFloraOccupant`: the burnt state and the burnt flora type.
pub const FLORA_STATE_BURNT: i32 = 3;
pub const FLORA_TYPE_BURNT: u32 = 0x29cf_f3cb;
/// The exemplar properties of AddStaticFloraData(key, exemplar), in its order.
const PROP_EXEMPLAR_ID: u32 = 0x21;
const PROP_FLORA_PARAMS: u32 = 0x083d_c35b;
const PROP_FLORA_FC: u32 = 0xea34_6888;
const PROP_FLORA_NEXT: u32 = 0x2a03_48ba;
const PROP_FLORA_F48: u32 = 0x2a03_48bb;
const PROP_FLORA_F4C: u32 = 0x2a03_48bc;
const PROP_FLORA_TABLE: u32 = 0x083d_c487;
const PROP_FLORA_F150: u32 = 0x083d_e16f;
const PROP_FLORA_BIT0: u32 = 0xe9d1_17c3;
const PROP_FLORA_BITS12: u32 = 0x6a37_ebb6;
const PROP_FLORA_FAMILIES: u32 = 0xa8f1_49c5;
const PROP_FLORA_F170: u32 = 0x49ca_c341;

use av_iface::get_property_value as prop_bool;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_i64;
use framework::cast::*;

/// Reads a list of u32 values from the property holder into the vector. Returns false when the property is missing.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let mut values = var.uint32_values();
    // A count with no stored values reads as zeros; a hostile count cannot force a huge allocation.
    let n = (var.get_count() as usize).min(values.len().max(4096));
    values.resize(n, 0);
    *out = values;
    true
}

/// The first `n` floats of property `id`. A property holding fewer than `n` floats yields None.
fn prop_floats(h: &dyn PropertyHolderInterface, id: u32, n: usize) -> Option<Vec<f32>> {
    let p = h.get_property(id)?;
    let var = p.get_property_value();
    let mut values = var.float32_values();
    if values.len() < n {
        return None;
    }
    values.truncate(n);
    Some(values)
}

/// strtoul as `ConvertToUint` calls it: spaces, a sign, the "0x" of base 16, the digits;
/// overflow gives `ULONG_MAX` and '-' negates.
fn strtoul(s: &str, base: u32) -> u64 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || (9..=13).contains(&b[i])) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if base == 16
        && i + 2 < b.len()
        && b[i] == b'0'
        && (b[i + 1] | 0x20) == b'x'
        && (b[i + 2] as char).is_ascii_hexdigit()
    {
        i += 2;
    }
    let mut v = 0u64;
    let mut over = false;
    while i < b.len() {
        let Some(d) = (b[i] as char).to_digit(base) else { break };
        match v.checked_mul(u64::from(base)).and_then(|x| x.checked_add(u64::from(d))) {
            Some(n) => v = n,
            None => over = true,
        }
        i += 1;
    }
    if over {
        u64::MAX
    } else if neg {
        v.wrapping_neg()
    } else {
        v
    }
}

/// Parses a C string as an unsigned number. A 0x or 0X prefix, or a hex letter before the first non-digit, selects base 16; otherwise base 10. Then uses strtoul.
pub fn convert_to_uint(s: &str) -> u64 {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == b'0' && (b[1] | 0x20) == b'x' {
        return strtoul(s, 16);
    }
    let mut base = 10;
    for &c in b {
        if c.is_ascii_uppercase() && c <= b'F' || c.is_ascii_lowercase() && c <= b'f' {
            base = 16;
            break;
        }
        if !c.is_ascii_digit() {
            break;
        }
    }
    strtoul(s, base)
}

/// The occupant carried by the occupant notifications (`GetVoid1`).
fn msg_occupant(msg: &MessageRef) -> Rc<dyn OccupantInterface> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
        .expect("the occupant of the notification (the original does not test)")
}

/// The occupant's property holder has `PROP_IGNORE_OCCUPANT`.
fn occupant_ignored(occ: &dyn OccupantInterface) -> bool {
    let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
    h.has_property(PROP_IGNORE_OCCUPANT)
}

/// Reads the `PlaceFlora` parameters from the message's parameter set: the first is a u32, and the next two are floats (x and z), in that order.
fn place_flora_parameters(msg: &MessageRef) -> (u32, f32, f32) {
    let params = framework::message2::take_unknown::<dyn CommandParameterSetInterface>(&**msg)
        .expect("GetVoid1 of PlaceFlora (the original does not test)");
    let param = |i: u32| params.index(i).expect("operator[] of PlaceFlora's parameters (the original does not test)");
    let t = param(0).get_val_uint32_2();
    let p1 = param(1).get_val_float32_2();
    let p2 = param(2).get_val_float32_2();
    (t, p1, p2)
}

/// Creates a new flora occupant object and returns its flora interface and its occupant interface over the same object.
fn new_flora_occupant() -> (Rc<dyn FloraOccupantInterface>, Rc<dyn OccupantInterface>) {
    let o = crate::flora_occupant::FloraOccupant::new();
    (o.clone() as Rc<dyn FloraOccupantInterface>, o as Rc<dyn OccupantInterface>)
}

fn same_occupant(a: &Rc<dyn OccupantInterface>, b: Option<&Rc<dyn OccupantInterface>>) -> bool {
    b.is_some_and(|b| Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>())
}

impl FloraSimulator {
    /// Adds static flora data under its key, returning false if the key is already present. Stores it, records its type in the type array, takes a reference, and adds the type to each family's list, creating the family when absent.
    /// Then, for every stored data in key order (the new one included): where a data's link equals the new type, the new data's link is set to that type; where a data's link equals the new data's key, its link becomes the type.
    pub fn add_static_flora_data_rc(&self, d: &Rc<StaticFloraData>) -> bool {
        let key = d.flora_type;
        let inserted = STATIC_FLORA_DATA_MAP.with(|m| {
            let mut m = m.borrow_mut();
            if m.contains_key(&key) {
                return false;
            }
            m.insert(key, d.clone());
            true
        });
        if !inserted {
            return false;
        }
        THREAD_STATE.with(|tls| tls.flora_type_array.borrow_mut().push(key));
        d.ref_count.set(d.ref_count.get().wrapping_add(1));
        THREAD_STATE.with(|tls| {
            let m = &tls.flora_family_map;
            let mut m = m.borrow_mut();
            for &fam in &d.values_158 {
                m.entry(fam).or_default().push(key);
            }
        });
        d.seed_type.set(key);
        let all: Vec<Rc<StaticFloraData>> = STATIC_FLORA_DATA_MAP.with(|m| m.borrow().values().cloned().collect());
        for e in &all {
            if e.dword_4 == key {
                d.seed_type.set(key);
            }
            if e.seed_type.get() == d.dword_4 {
                e.seed_type.set(key);
            }
        }
        true
    }

    /// Adds static flora data from an exemplar. If none is given, looks it up through the resource manager and returns false when it is not found.
    /// A new data object is initialised with defaults and filled from the exemplar's property holder: its type, 14 floats, optional values (one sets a flag when present), a second type, two floats, a 16x16 table scaled by 255 and truncated to bytes, a third type, flags, a list of values and a 64-bit value (both zeroed first).
    /// Then adds the data and releases it and the exemplar. Returns the result of the add.
    pub fn add_static_flora_data_from_exemplar(
        &self,
        key: &PersistResourceKey,
        ex: Option<&Rc<dyn ResExemplarInterface>>,
    ) -> bool {
        let ex: Rc<dyn ResExemplarInterface> = if let Some(e) = ex {
            e.clone()
        } else {
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test)");
            let Some(any) = rm.get_resource(key, IID_RES_EXEMPLAR_QI) else { return false };
            let Some(e) = any.role::<dyn ResExemplarInterface>() else { return false };
            e
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not tested)");
        let h: &dyn PropertyHolderInterface = &*h;
        let mut d = StaticFloraData::new();
        Self::make_default_static_flora_data(&mut d);
        d.exemplar = Some(ex.clone());
        h.get_property_u32(PROP_EXEMPLAR_ID, &mut d.flora_type);
        if let Some(f) = prop_floats(h, PROP_FLORA_PARAMS, 14) {
            let dst = [
                &mut d.maturity_age,
                &mut d.seeding_start_age,
                &mut d.seeding_interval,
                &mut d.seeds_per_seeding,
                &mut d.seeding_radius,
                &mut d.max_age_24,
                &mut d.max_age_28,
                &mut d.float_2c,
                &mut d.min_propagation_score,
                &mut d.seeding_probability,
                &mut d.float_38,
                &mut d.float_3c,
                &mut d.float_40,
                &mut d.float_44,
            ];
            for (o, v) in dst.into_iter().zip(f) {
                *o = v;
            }
        }
        if h.has_property(PROP_FLORA_FC) {
            d.elevation_inverted = 1;
        }
        h.get_property_u32(PROP_FLORA_NEXT, &mut d.dword_4);
        prop_f32(h, PROP_FLORA_F48, &mut d.float_48);
        prop_f32(h, PROP_FLORA_F4C, &mut d.float_4c);
        if let Some(f) = prop_floats(h, PROP_FLORA_TABLE, 256) {
            for (i, v) in f.iter().enumerate() {
                d.table[i / 16][i % 16] = cvttss2si64(*v * 255.0f32).trunc::<u8>();
            }
        }
        h.get_property_u32(PROP_FLORA_F150, &mut d.dword_150);
        d.flags = (d.flags & 0xf8) | 6;
        let mut b = false;
        if prop_bool(h, PROP_FLORA_BIT0, &mut b) {
            d.flags = u32::from(b) | (d.flags & 0xfe);
        }
        if prop_bool(h, PROP_FLORA_BITS12, &mut b) {
            d.flags &= if b { 0xfb } else { 0xfd };
        }
        let mut v = Vec::new();
        prop_u32s(h, PROP_FLORA_FAMILIES, &mut v);
        d.values_158 = v;
        d.property_value = 0;
        prop_i64(h, PROP_FLORA_F170, &mut d.property_value);
        let d = Rc::new(d);
        let r = self.add_static_flora_data_rc(&d);
        d.release();
        drop(ex);
        r
    }

    /// Returns false for unknown types. The lot-savvy altitude and sea level at (x, z) are checked: off a lot, the position must be at or above sea level unless a flag is set, and the face normal's y must exceed 1 minus a threshold.
    /// The box around (x, z) runs from altitude - 16 to altitude plus a field, must have non-negative x and z, and must fit in the city. Then no occupant from the blocking filter in that box (other than the one given) may intersect it.
    pub fn location_is_ok_for_new_flora(
        &self,
        t: u32,
        x: f32,
        z: f32,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(d) = static_flora_data(t) else { return false };
        let lm = self.lot_manager.borrow().clone().expect("+0x40 lot manager (the original does not test)");
        let mut on_lot = false;
        let alt = lm.get_lot_savvy_terrain_altitude(x, z, Some(&mut on_lot));
        let terrain = self.terrain.borrow().clone().expect("+0x38 terrain (the original does not test)");
        let sea = terrain.get_sea_level();
        if !on_lot {
            if !(alt >= sea || d.elevation_inverted != 0) {
                return false;
            }
            let mut n = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            terrain.get_face_normal(x, z, &mut n);
            if !(n.y > 1.0f32 - d.float_2c) {
                return false;
            }
        }
        let r = d.float_40;
        let lo = [x - r, -16.0f32 + alt, z - r];
        let hi = [r + x, alt + d.float_44, r + z];
        if lo[0] < 0.0 || lo[2] < 0.0 {
            return false;
        }
        if hi[0] > ctx().city().size_x() {
            return false;
        }
        if hi[2] > ctx().city().size_z() {
            return false;
        }
        let filter = self.blocking_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        self.occupant_manager().get_occupants_by_b_box_filter(
            &mut list,
            Some(&lo),
            Some(&hi),
            filter.as_ref(),
            u32::MAX,
        );
        let mut ok = true;
        for o in list.drain(..) {
            if ok && !same_occupant(&o, occ) {
                let mut lo2 = [0.0f32; 3];
                let mut hi2 = [0.0f32; 3];
                o.get_bounding_box(&mut lo2, &mut hi2);
                if GeometryUtilities::bounding_boxes_intersect(&lo, &hi, &lo2, &hi2, None, None) {
                    ok = false;
                }
            }
        }
        ok
    }

    /// Finds the best flora type at (x, z). Reads the moisture type and both elevation indices, then scores each type in key order (skipping flagged ones) by its table byte divided by 255.
    /// The first strictly greater score wins. Writes the score out and returns the type, or 0 when none beats 0.
    pub fn get_best_flora_type_for_location(&self, x: f32, z: f32, score: &mut f32) -> i32 {
        let w = self.weather_sim.borrow().clone().expect("+0x28 weather (the original does not test)");
        let m = w.get_moisture_type(x, z);
        let e0 = self.get_elevation_index(x, z, false);
        let e1 = self.get_elevation_index(x, z, true);
        let all: Vec<(u32, Rc<StaticFloraData>)> =
            STATIC_FLORA_DATA_MAP.with(|mp| mp.borrow().iter().map(|(k, v)| (*k, v.clone())).collect());
        let mut best = 0.0f32;
        let mut t = 0i32;
        for (k, d) in &all {
            if d.flags & 1 == 0 {
                let e = if d.elevation_inverted == 0 { e0 } else { e1 };
                let i = i64::from(e) * 16 + i64::from(m);
                let b = d.table.as_flattened()
                    [usize::try_from(i).expect("score index (the original reads out of the table)")];
                let v = (i32::from(b).to_f32_lossy()) * f32::from_bits(0x3b80_8081);
                if v > best {
                    t = (*k).cast_signed();
                    best = v;
                }
            }
        }
        *score = best;
        t
    }

    /// Advances a cluster type. If b is reached from a through link fields, returns b's link. Otherwise, if a is reached from b, returns a's link. Otherwise returns 0, since a missing type ends a chain.
    pub fn advance_cluster_type(&self, a: u32, b: u32) -> u32 {
        let next = |t: u32| static_flora_data(t).map_or(0, |d| d.dword_4);
        let mut v = a;
        while v != 0 {
            if v == b {
                return next(b);
            }
            match static_flora_data(v) {
                Some(d) => v = d.dword_4,
                None => break,
            }
        }
        let mut v = b;
        while v != 0 {
            if v == a {
                return next(a);
            }
            match static_flora_data(v) {
                Some(d) => v = d.dword_4,
                None => return 0,
            }
        }
        0
    }

    /// Adds a new flora occupant of the given type at (x, y, z). A nonzero type must be valid; type 0 picks the best type for the location, and no type yields null.
    /// Unless `skip_checks` is set, while the type has static data, it lists the flora occupants in a doubled box around the position. Each one whose cluster type with ours is nonzero is a candidate: it is removed if the location is OK for the new centre and count, which are then updated. A count under 2 ends the loop.
    /// The final location check for the type must pass. The new occupant gets a random orientation from 0 to 4 and its height from the lot altitude (raised to sea level unless flagged) when y <= 0. Negative or NaN y yields null.
    /// It also takes the static data, position, birth date and last seeding date set to now, is initialised, and is added. Returns its occupant interface.
    pub fn add_new_flora_occupant_at(
        &self,
        t: u32,
        pos: &mut [f32; 3],
        skip_checks: bool,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let mut t = t;
        let valid = FloraSimulatorInterface::is_flora_type_valid(self, t);
        if t != 0 && !valid {
            return None;
        }
        if t == 0 {
            let mut score = 0.0f32;
            t = self.get_best_flora_type_for_location(pos[0], pos[2], &mut score).cast_unsigned();
            if t == 0 {
                return None;
            }
        }
        if !skip_checks {
            while let Some(d) = static_flora_data(t) {
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                let terrain = self.terrain.borrow().clone().expect("+0x38 terrain (the original does not test)");
                let h = terrain.get_altitude(pos[0], pos[2]);
                // The same two stack arrays take the query box and then each GetBoundingBox.
                let mut lo = [pos[0] - d.float_48, h - d.float_4c, pos[2] - d.float_48];
                let mut hi = [pos[0] + d.float_48, h + d.float_4c, d.float_48 + pos[2]];
                self.occupant_manager().get_occupants_by_b_box(
                    &mut list,
                    Some(&lo),
                    Some(&hi),
                    OCCUPANT_TYPE_FLORA,
                    u32::MAX,
                );
                pos[0] = pos[0] + pos[0];
                pos[1] = pos[1] + pos[1];
                pos[2] = pos[2] + pos[2];
                let mut count = 1i32;
                for occ in list.drain(..) {
                    let fl = qi_flora_occupant(&*occ);
                    if let Some(fl) = &fl {
                        let nt = self.advance_cluster_type(fl.get_flora_type().cast_unsigned(), t);
                        if nt != 0 {
                            occ.get_bounding_box(&mut lo, &mut hi);
                            let n = count + 1;
                            let f = 0.5f32 / n.to_f32_lossy();
                            let sx = lo[0] + hi[0] + pos[0];
                            let sz = lo[2] + hi[2] + pos[2];
                            if FloraSimulatorInterface::location_is_ok_for_new_flora(
                                self,
                                nt,
                                f * sx,
                                f * sz,
                                Some(&occ),
                            ) {
                                self.occupant_manager().remove_occupant(Some(&occ), true, 0);
                                pos[0] = sx;
                                pos[2] = sz;
                                t = nt;
                                count = n;
                            }
                        }
                    }
                    // The original Releases the listed occupant, then the QI'd flora interface.
                    drop(occ);
                    drop(fl);
                }
                let f = 0.5f32 / count.to_f32_lossy();
                pos[0] *= f;
                pos[1] = -1.0;
                pos[2] *= f;
                if count < 2 {
                    break;
                }
            }
            if !FloraSimulatorInterface::location_is_ok_for_new_flora(self, t, pos[0], pos[2], None) {
                return None;
            }
        }
        // Rc ownership: the AddRef after `new` and the Release at the end are the Rc's.
        let (fl, occ) = new_flora_occupant();
        fl.set_flora_type(t);
        let orientation = self.st.borrow_mut().random.random_sint32_range_uniform(0, 4);
        fl.set_orientation(orientation.cast_unsigned());
        if pos[1] <= 0.0 {
            let terrain = self.terrain.borrow().clone().expect("+0x38 terrain (the original does not test)");
            let sea = terrain.get_sea_level();
            let d = static_flora_data(t);
            let lm = self.lot_manager.borrow().clone().expect("+0x40 lot manager (the original does not test)");
            let alt = lm.get_lot_savvy_terrain_altitude(pos[0], pos[2], None);
            pos[1] = alt;
            // Keeps the altitude below sea level where the elevation-inverted flag says so.
            let fc = d.expect("the static data of the type (the original reads +0xc of null)").elevation_inverted;
            pos[1] = if alt < sea { if fc != 0 { alt } else { sea } } else { alt };
        }
        if pos[1] < 0.0 || pos[1].is_nan() {
            return None;
        }
        if let Some(d) = static_flora_data(t) {
            fl.set_static_flora_data(Some(&d));
        }
        // SetPosition is slot 21 of the primary vtable; the OccupantInterface slot is its thunk.
        occ.set_position(pos);
        let sim = self.simulator.borrow().clone().expect("+0x30 simulator (the original does not test)");
        fl.set_birth_date(sim.get_sim_date_number().cast_unsigned());
        fl.set_last_seeding_date(fl.get_birth_date().cast_unsigned());
        occ.init();
        if !FloraSimulatorInterface::add_new_flora_occupant(self, Some(&occ)) {
            return None;
        }
        let r = fl.as_occupant()?;
        let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        r.get_bounding_city_cells(&mut cells);
        Some(r)
    }

    /// Demolishes a flora occupant by removing it from the occupant manager.
    pub fn demolish_flora_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>, _a: i32) -> bool {
        self.occupant_manager().remove_occupant(occ, true, 0)
    }

    /// The loop of DemolishFloraInCellArea/DemolishFloraInBoundingBox: `DemolishFloraOccupant` of
    /// each (all of them), true when every one gave true.
    fn demolish_list(&self, list: &mut Vec<Rc<dyn OccupantInterface>>) -> bool {
        let mut ok = true;
        for o in list.drain(..) {
            if !self.demolish_flora_occupant(Some(&o), 0) {
                ok = false;
            }
        }
        ok
    }

    /// Demolishes the flora occupants on the rect's standard cells. Returns true when none are listed.
    pub fn demolish_flora_in_cell_area(&self, rect: &GridRect<i32>, _a: i32) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !self.occupant_manager().get_occupants_by_standard_city_cells(
            &mut list,
            Some(&[rect.x1, rect.y1]),
            Some(&[rect.x2, rect.y2]),
            OCCUPANT_TYPE_FLORA,
            u32::MAX,
        ) {
            return true;
        }
        self.demolish_list(&mut list)
    }

    /// Demolishes the flora occupants inside the box. Returns true when none are listed.
    pub fn demolish_flora_in_bounding_box(&self, lo: &[f32; 3], hi: &[f32; 3], _a: i32) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !self.occupant_manager().get_occupants_by_b_box(&mut list, Some(lo), Some(hi), OCCUPANT_TYPE_FLORA, u32::MAX)
        {
            return true;
        }
        self.demolish_list(&mut list)
    }

    /// Kills a flora occupant, returning false unless it is flagged. If it is not yet burnt, sets its state to burnt, sets its type to the burnt-flora type and its static data, sends the state-change message, and adds it to the back of the burnt list. Returns true.
    pub fn kill_flora_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("cISC4Occupant* (the original does not test)");
        let Some(fl) = qi_flora_occupant(&**occ) else { return false };
        if !occ.is_flag_set(1) {
            return false;
        }
        if fl.get_state() != FLORA_STATE_BURNT {
            fl.set_state(FLORA_STATE_BURNT);
            fl.set_flora_type(FLORA_TYPE_BURNT);
            let d = static_flora_data(FLORA_TYPE_BURNT);
            fl.set_static_flora_data(d.as_ref());
            occ.post_occupant_message(MSG_FLORA_OCCUPANT_STATE, 0);
            self.burnt.borrow_mut().push(Some(occ.clone()));
        }
        true
    }

    /// The flora cheat of `DoMessage` (argc >= 2): "on" sets `flora_enabled` (no `EnableFlora`);
    /// "off" calls EnableFlora(false); "preserve" sets the preserve flag ("preserve off" clears
    /// it); "propogation" sets `seeding_enabled` and `seeding_cheat` ("... off" clears both);
    /// "blast N M S" (parsed as unsigned integers).
    fn flora_cheat(&self, argv: &[&str]) {
        let arg = |i: usize| argv.get(i).copied().unwrap_or("");
        let off = || argv.len() >= 3 && argv[2].eq_ignore_ascii_case("off");
        match argv[1].to_ascii_lowercase().as_str() {
            "on" => {
                if self.flora_enabled() != 1 {
                    self.set_flora_enabled(1);
                }
            }
            "off" => self.enable_flora(false),
            "preserve" => {
                self.set_preserve_flora(1);
                if off() {
                    self.set_preserve_flora(0);
                }
            }
            "propogation" => {
                self.set_seeding_enabled(1);
                self.set_seeding_cheat(1);
                if off() {
                    self.set_seeding_enabled(0);
                    self.set_seeding_cheat(0);
                }
            }
            "blast" => {
                let n = convert_to_uint(arg(2)).trunc::<u32>();
                let m = convert_to_uint(arg(3)).trunc::<u32>();
                let s = convert_to_uint(arg(4)).trunc::<u32>();
                self.flora_blast(n, m, s);
            }
            _ => {}
        }
    }

    /// Simulates a blast. N centres are placed uniformly across the city, rounded through f32. Each gets M seeds at Gaussian offsets of scale S.
    /// Seeds inside the city (non-negative, x below the city width, z at most the depth) get a seed of the best type for that location.
    fn flora_blast(&self, n: u32, m: u32, s: u32) {
        let s = f64::from(s);
        let mut i = 0u32;
        while i != n {
            let a = self.st.borrow_mut().random.random_double_uniform();
            let sx = f64::from(self.city_size_x());
            let b = self.st.borrow_mut().random.random_double_uniform();
            if m != 0 {
                let cx = f64::from((a * sx).to_f32_lossy());
                let cz = f64::from((b * f64::from(self.city_size_z())).to_f32_lossy());
                let mut j = 0u32;
                loop {
                    let g1 = self.st.borrow_mut().random.random_double_gaussian();
                    let g2 = self.st.borrow_mut().random.random_double_gaussian();
                    let x = (g1 * s + cx).to_f32_lossy();
                    let z = (g2 * s + cz).to_f32_lossy();
                    if x >= 0.0 && z >= 0.0 && self.city_size_x() > x && self.city_size_z() >= z {
                        let mut score = 0.0f32;
                        let t = self.get_best_flora_type_for_location(x, z, &mut score);
                        self.drop_seed(t.cast_unsigned(), x, z);
                    }
                    j += 1;
                    if j >= m {
                        break;
                    }
                }
            }
            i = i.wrapping_add(1);
        }
    }
}

impl Object for FloraSimulator {
    // Supports the serializable, message-target and simulator interfaces, adding a reference on success. Other IIDs return false and leave out untouched.
    // AddRef increments the count. Release decrements it, and on the last release shuts down and frees the object; here the last Rc frees it.
    framework::interfaces! { FloraSimulator [ref_count => FloraSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn FloraSimulatorInterface,
    } }
}

impl Serializable for FloraSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        FloraSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        FloraSimulator::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the simulator's class identifier.
        return CLSID_FLORA_SIMULATOR
    }
}

/// DBSegmentOStreamInterface derives from OStream in the original (the same slots 3..20), so
/// `SaveObliterated` hands the stream to Write(OStream&) as is. The av_iface traits are
/// separate: this view forwards each slot (as av_lib's `SegmentOStreamView`, which is private).
struct FloraOStreamView(Rc<dyn DBSegmentOStreamInterface>);

// The interface lookup goes to the stream's `Rc` (a converted stream answers only there); AddRef and
// Release are the `Rc` (the view holds one).
impl Object for FloraOStreamView {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.0.clone().by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
}

impl OStream for FloraOStreamView {
    /// The segment stream this view wraps.
    fn as_db_segment_o_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentOStreamInterface>> {
        Some(self.0.clone())
    }
    framework::delegate! { to self.0;
        fn flush(&self);
        fn set_sint8(&self, value: i8) -> bool;
        fn set_uint8(&self, value: u8) -> bool;
        fn set_sint16(&self, value: i16) -> bool;
        fn set_uint16(&self, value: u16) -> bool;
        fn set_sint32(&self, value: i32) -> bool;
        fn set_uint32(&self, value: u32) -> bool;
        fn set_sint64(&self, value: i64) -> bool;
        fn set_uint64(&self, value: u64) -> bool;
        fn set_float32(&self, value: f32) -> bool;
        fn set_float64(&self, value: f64) -> bool;
    }
    fn set_rz_char_str(&self, value: &std::ffi::CStr) -> u32 {
        let s = value;
        u32::from(self.0.set_rz_char_str(&s.to_string_lossy()))
    }
    framework::delegate! { to self.0;
        fn set_gz_str(&self, string: &EngineString) -> bool;
        fn set_gz_serializable(&self, serializable: &dyn Serializable) -> bool;
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.0.set_void(value)
    }
    framework::delegate! { to self.0;
        fn get_error(&self) -> bool;
        fn set_user_data(&self, user_data: Option<&Rc<dyn VariantInterface>>);
        fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>>;
    }
}

impl FloraSimulator {
    /// Writes every flora occupant to the segment and always returns true.
    /// Occupants are collected with an occupant-manager cell query for the flora type 0x74758926, with no filter.
    /// The list size is written first as record (0xc9bb3fc6, 0xc9bb3fc7, 1), version 0, when that record opens.
    /// Each occupant i (counting all of them, opened or not) is then written as record (0xc9bb3fc6, 0x4a664f83, i), version 0: it is opened, flag 1 is cleared, the occupant is serialized, and flag 1 is set. The occupant is released before the stream is dropped.
    /// This goes through the occupant's serializable interface rather than downcasting to the flora occupant type. The dispatch reaches the same write routine, and the add-ref/release pair cancels out. Releasing the occupant is dropping its `Rc`.
    pub fn save_obliterated(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        self.occupant_manager().get_occupants_by_occupant_manager_cells(
            &mut list,
            None,
            None,
            OCCUPANT_TYPE_FLORA,
            u32::MAX,
        );
        let count = list.len().trunc::<u32>();
        {
            let ss = AutoSaveStream::new(seg, OBLITERATED_TYPE, OBLITERATED_COUNT_GROUP, 1, 0);
            if ss.is_open() {
                ss.output_stream.as_ref().expect("open stream").set_uint32(count);
            }
        }
        for (i, occ) in list.into_iter().enumerate() {
            let ss = AutoSaveStream::new(seg, OBLITERATED_TYPE, OBLITERATED_OCCUPANT_GROUP, i.trunc::<u32>(), 0);
            if ss.is_open() {
                occ.clear_flag(1);
                let view = FloraOStreamView(ss.output_stream.clone().expect("open stream"));
                let ser = occ
                    .as_flora_occupant()
                    .and_then(av_iface::FloraOccupantInterface::as_serializable)
                    .expect("cSC4FloraOccupant (static_cast in the original)");
                ser.write(&view);
                occ.set_flag(1);
            }
            drop(occ);
            drop(ss);
        }
        true
    }
}

impl FloraSimulatorInterface for FloraSimulator {
    fn init(&self) -> bool {
        FloraSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        FloraSimulator::shutdown(self)
    }
    /// Adds static flora data passed as a reference-counted handle.
    fn add_static_flora_data(&self, static_flora_data: Option<&Rc<StaticFloraData>>) -> bool {
        let d = static_flora_data.expect("cSC4StaticFloraData* (the original does not test)").clone();
        self.add_static_flora_data_rc(&d)
    }
    /// Adds static flora data built from a persistence resource key and an exemplar.
    fn add_static_flora_data_from_exemplar(
        &self,
        key: &PersistResourceKey,
        res_exemplar: Option<&Rc<dyn ResExemplarInterface>>,
    ) -> bool {
        FloraSimulator::add_static_flora_data_from_exemplar(self, key, res_exemplar)
    }
    /// Looks up the static flora data for a type in the map.
    fn get_static_flora_data(&self, type_id: u32) -> Option<Rc<StaticFloraData>> {
        static_flora_data(type_id)
    }
    /// With no output array, the count is written to the out-parameter and returned.
    /// Otherwise the count is clamped to the array's length, that many types are copied out, and the count is returned (0 when it is 0).
    fn get_all_flora_types(&self, out_values: Option<&mut [u32]>, out_all_flora_types: &mut u32) -> u32 {
        THREAD_STATE.with(|tls| {
            let a = &tls.flora_type_array;
            let a = a.borrow();
            let len = a.len().trunc::<u32>();
            let Some(out) = out_values else {
                *out_all_flora_types = len;
                return len;
            };
            if *out_all_flora_types > len {
                *out_all_flora_types = len;
            }
            let mut r = 0u32;
            let mut i = 0u32;
            while i < *out_all_flora_types {
                out[i as usize] = a[i as usize];
                i += 1;
                r = *out_all_flora_types;
            }
            r
        })
    }
    /// Clears the output vector, then appends all flora types in insertion order.
    fn get_all_flora_types_vec(&self, out_values: &mut Vec<u32>) {
        out_values.clear();
        THREAD_STATE.with(|tls| out_values.extend_from_slice(&tls.flora_type_array.borrow()));
    }
    /// Clears the output vector, then appends the family type keys in map order.
    fn get_all_flora_family_types(&self, out_values: &mut Vec<u32>) {
        out_values.clear();
        THREAD_STATE.with(|tls| out_values.extend(tls.flora_family_map.borrow().keys().copied()));
    }
    /// Returns whether the type is a key of the static flora data map.
    fn is_flora_type_valid(&self, flora_type: u32) -> bool {
        STATIC_FLORA_DATA_MAP.with(|m| m.borrow().contains_key(&flora_type))
    }
    /// Returns whether the type is a key of the family map or, failing that, a key of the static flora data map.
    fn is_flora_family_type_valid(&self, flora_family_type: u32) -> bool {
        THREAD_STATE.with(|tls| tls.flora_family_map.borrow().contains_key(&flora_family_type))
            || STATIC_FLORA_DATA_MAP.with(|m| m.borrow().contains_key(&flora_family_type))
    }
    /// Inserts each flora type the filter accepts into the set, in key order. With no filter, all types are accepted.
    /// Returns the number of accepted types, counting those already in the set.
    fn get_flora_types_by_filter(
        &self,
        out_values: &mut UnorderedSet<u32>,
        flora_type_filter: Option<&Rc<dyn FloraTypeFilter>>,
    ) -> u32 {
        let keys: Vec<u32> = STATIC_FLORA_DATA_MAP.with(|m| m.borrow().keys().copied().collect());
        let mut n = 0u32;
        for k in keys {
            if flora_type_filter.is_none_or(|f| f.filter_flora_type(k)) {
                out_values.insert(k);
                n = n.wrapping_add(1);
            }
        }
        n
    }
    /// For an unknown family, returns 0.
    /// Otherwise inserts the family's types into the set in order and returns how many there are.
    fn get_flora_types_by_family(&self, out_values: &mut UnorderedSet<u32>, family_type: u32) -> u32 {
        let Some(v) = THREAD_STATE.with(|tls| tls.flora_family_map.borrow().get(&family_type).cloned()) else {
            return 0;
        };
        for &t in &v {
            out_values.insert(t);
        }
        v.len().trunc::<u32>()
    }
    fn location_is_ok_for_new_flora(
        &self,
        flora_type: u32,
        x: f32,
        z: f32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        FloraSimulator::location_is_ok_for_new_flora(self, flora_type, x, z, occupant)
    }
    fn get_best_flora_type_for_location(&self, x: f32, z: f32, out_best_score: &mut f32) -> i32 {
        FloraSimulator::get_best_flora_type_for_location(self, x, z, out_best_score)
    }
    /// Without an occupant manager, returns false.
    /// Otherwise inserts the occupant through the manager with flag 0.
    fn add_new_flora_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(om) = self.occupant_manager.borrow().clone() else { return false };
        om.insert_occupant(occupant, 0)
    }
    fn add_new_flora_occupant_at(
        &self,
        flora_type: u32,
        position: &mut [f32; 3],
        is_new: bool,
    ) -> Option<Rc<dyn OccupantInterface>> {
        FloraSimulator::add_new_flora_occupant_at(self, flora_type, position, is_new)
    }
    fn demolish_flora_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, flags: i32) -> bool {
        FloraSimulator::demolish_flora_occupant(self, occupant, flags)
    }
    fn demolish_flora_in_cell_area(&self, rect: &GridRect<i32>, flags: i32) -> bool {
        FloraSimulator::demolish_flora_in_cell_area(self, rect, flags)
    }
    fn demolish_flora_in_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3], radius: i32) -> bool {
        FloraSimulator::demolish_flora_in_bounding_box(self, min_corner, max_corner, radius)
    }
    /// Flora demolition always costs 0.
    fn get_cost_of_occupant_demolition(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: i32) -> i32 {
        0
    }
    fn kill_flora_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        FloraSimulator::kill_flora_occupant(self, occupant)
    }
    /// Writes the flora occupants to the persistence segment.
    fn save_obliterated(&self, persist_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        FloraSimulator::save_obliterated(self, persist_segment)
    }
}

impl MessageTarget2Interface for FloraSimulator {
    /// Handles simulator messages and always returns true.
    /// The flora cheat (message 0x230e27ac with Data1 0x95bdc9c and at least two arguments) runs `flora_cheat`. Any other cheat, or a short one, falls through to the reload path.
    /// Monthly agent: stores Data1 in the monthly field and runs the monthly simulation. Daily: runs the daily simulation.
    /// When an occupant is inserted or removed, unless its holder has flag 0x29244db, the inserted or removed handler runs with Data3.
    /// Message 0x26d31ec5 sets the simulator's flag to 1. Message 0x26d31ec4 copies its secondary field into that flag.
    /// `place_flora` adds a flora occupant of the given type at (p1, p2) with z fixed at -1, and passes `false`.
    /// On a terrain change (terrain set and initialized), the cell rectangle given by Data1 and Data2 is clamped to the city, and the altitude change handler runs for it.
    /// Reload: when Data2 is a flora type, the arrays and maps are emptied and the standard flora types are loaded again. When Data2 is 0x1a2fdb6a, the tunable values are re-read.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::Cheat(_) => {
                if msg.get_data(1) == u64::from(CHEAT_MAKE_FLORA_AVAILABLE) {
                    let text = msg.get_string().unwrap_or_default();
                    let argv: Vec<&str> = text.split_whitespace().collect();
                    if argv.len() >= 2 {
                        self.flora_cheat(&argv);
                        return true;
                    }
                }
            }
            msg::GraphsView(_) => {
                self.set_sim_day(<msg::GraphsView as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().day);
                self.do_monthly_simulation();
                return true;
            }
            msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg);
                if occupant_ignored(&*occ) {
                    return true;
                }
                let t =
                    <msg::OccupantRemoved as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().occupant_type;
                self.do_occupant_removed(Some(&occ), t);
                return true;
            }
            msg::SeedingOn(_) => {
                self.set_seeding_enabled(1);
                return true;
            }
            msg::OccupantInserted(_) => {
                let occ = msg_occupant(msg);
                if occupant_ignored(&*occ) {
                    return true;
                }
                let t = <msg::OccupantInserted as MessageId>::take(msg::AsMessage2::as_message2(msg))
                    .unwrap()
                    .occupant_type;
                self.do_occupant_inserted(&occ, t);
                return true;
            }
            msg::AdvisorSystemB(_) => {
                self.set_seeding_enabled(self.seeding_cheat());
                return true;
            }
            msg::CmdPlaceFlora(_) => {
                let (t, p1, p2) = place_flora_parameters(msg);
                let mut pos = [p1, p2, -1.0f32];
                self.add_new_flora_occupant_at(t, &mut pos, false);
                return true;
            }
            msg::TerrainEditA(_) => {
                let Some(terrain) = self.terrain.borrow().clone() else { return true };
                if !terrain.is_initialized() {
                    return true;
                }
                let d1 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().x_span;
                let d2 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().z_span;
                let (x1, x2) = (d1 >> 16, (d1 & 0xffff).cast_signed());
                let (z1, z2) = (d2 >> 16, (d2 & 0xffff).cast_signed());
                let mut r =
                    GridRect { x1: x1.wrapping_sub(1).cast_signed(), y1: z1.wrapping_sub(1).cast_signed(), x2, y2: z2 };
                if x1 == 0 {
                    r.x1 = 0;
                }
                if x2 >= self.cell_count_x() {
                    r.x2 = self.cell_count_x() - 1;
                }
                if z1 == 0 {
                    r.y1 = 0;
                }
                if z2 >= self.cell_count_z() {
                    r.y2 = self.cell_count_z() - 1;
                }
                self.do_terrain_altitude_change(&r);
                return true;
            }
            msg::Daily(_) => {
                self.do_daily_simulation();
                return true;
            }
            msg::ExemplarChanged(_) => {}
            _ => return true,
        });
        msg.get_data(1);
        let inst = msg.get_data(2).trunc::<u32>();
        if static_flora_data(inst).is_some() {
            THREAD_STATE.with(|tls| tls.flora_type_array.borrow_mut().clear());
            STATIC_FLORA_DATA_MAP.with(|m| m.borrow_mut().clear());
            THREAD_STATE.with(|tls| tls.flora_family_map.borrow_mut().clear());
            self.load_all_standard_flora_types();
        }
        if inst != FLORA_TUNABLES_INSTANCE {
            return true;
        }
        self.read_simulator_tunable_values();
        true
    }
}

impl Drop for FloraSimulator {
    /// Clears the burnt list. The handles are dropped here rather than released by hand, and the iterator's vector is dropped as well.
    fn drop(&mut self) {
        self.burnt.get_mut().clear();
        self.st.get_mut().iterator.drop_d1();
    }
}

mod burnt_list;
pub use burnt_list::{BurntEntry, BurntList};

#[cfg(test)]
mod tests_behaviour;
#[cfg(test)]
mod tests_burnt_scaling;
#[cfg(test)]
mod tests_daily;
#[cfg(test)]
mod tests_helpers;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_save_and_tunables;
#[cfg(test)]
mod tests_save_obliterated;
#[cfg(test)]
mod tests_score;
