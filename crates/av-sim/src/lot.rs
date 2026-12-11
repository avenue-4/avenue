//! Differences from the original game:
//! - The list of lots held by a business unit is a `Vec` (same order); the reference-count pairs
//!   of temporaries are `Rc` clones and drops.
//! - Unlike the original game, releasing with a count below 2 would run the deleting
//!   destructor; here the owner's `Rc` frees the memory, so only the return value (0) is kept.

use av_iface::msg;
use av_iface::prelude::ctx;
use framework::message2::MessageServer2Ext;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_i32_checked, read_u32_checked};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use ::av_lib::occupant_filter::{DefaultOccupantFilter, RealisticOccupantFilter};
use ::av_lib::property::PropertyHolder;
use av_iface::*;
use framework::cast::*;
use framework::random::RandomSuper;

/// Block size of the fixed-size lot allocator, equal to the size of a lot.
pub const LOT_ALLOCATOR_SIZE: u32 = 0xf8;
/// Salt xor-ed into the random generator's seed.
pub const LOT_RANDOM_SALT: u32 = 0x0c09_c461;

/// `sRandom` is the file's random generator. The header constants are kept once here: the allocator block size is [`LOT_ALLOCATOR_SIZE`], and the generator is seeded from the local time in seconds since Julian day 0 (a program-start generator), xor-ed with [`LOT_RANDOM_SALT`] (just the salt when the date's julian day is 0).
/// Seeded on first use or in [`global_init`], rather than at image load.
pub static RANDOM: LazyLock<Mutex<RandomSuper>> =
    LazyLock::new(|| Mutex::new(RandomSuper::new(static_random_seed(local_now(), LOT_RANDOM_SALT)).game_static()));

/// Seeds [`RANDOM`] once, at startup.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}

// ---------------------------------------------------------------------------------------------
// BusinessUnit
// ---------------------------------------------------------------------------------------------

/// Class ID used when serializing a business unit.
pub const CLSID_BUSINESS_UNIT: u32 = 0x4a23_2da8;

/// Interface pointers and the property holder base sit at the start of the struct.
/// The holder's count is this object's refcount, and the member lots are stored in `members`.
pub struct BusinessUnit {
    /// Self handle: `as_unit` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The property holder base, with its own vector stored inside it.
    /// The interface lookup does not hand it out.
    holder: PropertyHolder,
    /// A list of lots, each held through a reference-counted pointer.
    members: RefCell<Vec<Rc<dyn LotInterface>>>,
}

impl BusinessUnit {
    /// Constructs an empty business unit: the property-holder base and an empty lot list.
    /// Dropping a business unit clears the lot list (releasing each lot) and drops the property-holder base; here the field drops do both.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), holder: PropertyHolder::new(), members: RefCell::new(Vec::new()) })
    }

    /// The property holder base.
    pub fn property_holder(&self) -> &PropertyHolder {
        &self.holder
    }

    fn as_unit(&self) -> Rc<dyn BusinessUnitInterface> {
        self.me.upgrade().expect("cSC4BusinessUnit outside its Rc")
    }
}

fn same_lot(a: &Rc<dyn LotInterface>, b: &Rc<dyn LotInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

impl Object for BusinessUnit {
    // Answers queries for the serializable interface, the base interface (id 1) and the business unit interface by returning true and adding a reference. Other interfaces return false, with no delegation to the property holder.
    // Release with a count of 2 or more decrements it; otherwise the Rc's drop runs. The count is not behaviour, so the trait defaults are used.
    framework::interfaces! { BusinessUnit {
        dyn Serializable,
        dyn Object,
        dyn BusinessUnitInterface,
    } }
}

impl BusinessUnitInterface for BusinessUnit {
    /// Appends the lot unless the list already contains it (pointer comparison), then sets this unit on the lot in both cases. No null check is made on the lot.
    fn add(&self, new_lot: Option<&Rc<dyn LotInterface>>) {
        let lot = new_lot.expect("null cISC4Lot* (the original crashes in SetUnit)");
        let found = self.members.borrow().iter().any(|m| same_lot(m, lot));
        if !found {
            self.members.borrow_mut().push(lot.clone());
        }
        lot.set_unit(Some(&self.as_unit()));
    }

    /// Removes every entry matching the lot, then clears the lot's unit and its travel designation. No null check is made on the lot.
    fn remove(&self, lot_to_remove: Option<&Rc<dyn LotInterface>>) {
        let lot = lot_to_remove.expect("null cISC4Lot* (the original crashes in SetUnit)");
        // The removed Rcs drop after the borrow ends (a lot's Drop may reach this unit).
        let removed: Vec<Rc<dyn LotInterface>> = {
            let mut members = self.members.borrow_mut();
            let (gone, kept): (Vec<_>, Vec<_>) = members.drain(..).partition(|m| same_lot(m, lot));
            *members = kept;
            gone
        };
        drop(removed);
        lot.set_unit(None);
        lot.set_travel_designate(None);
    }

    /// Returns a copy of the member lots.
    fn get_members(&self) -> Vec<Rc<dyn LotInterface>> {
        self.members.borrow().clone()
    }
}

impl Serializable for BusinessUnit {
    /// Writes version 1, the lot count, then each lot in order as a serializable. Returns true when the stream has no error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        let members = self.members.borrow().clone();
        ostream.set_uint32(members.len().trunc::<u32>());
        let s = ostream;
        for lot in &members {
            write_serializable_rc(s, Some(lot));
        }
        !ostream.get_error()
    }

    /// Requires version 1, reads the count, then reads that many lots and appends them to the existing list (no clear). A lot that reads as null is still appended, and reading stops there.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version = 0u16;
        istream.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut count = 0u32;
        istream.get_uint32(&mut count);
        let s = istream;
        for _ in 0..count {
            let lot: Option<Rc<dyn LotInterface>> =
                ::av_lib::load_save::read_serializable::<dyn LotInterface>(s, false).ok().flatten();
            let lot = lot.expect("SC4ReadGZSerializable gave a null cISC4Lot (the original crashes)");
            self.members.borrow_mut().push(lot);
        }
        !istream.get_error()
    }

    framework::gzclsid! {
        /// The business unit's class id.
        return CLSID_BUSINESS_UNIT
    }
}

// ---------------------------------------------------------------------------------------------
// InsideLotOccupantFilter
// ---------------------------------------------------------------------------------------------

/// Occupant filter bounded by the lot's world rectangle, with a default and a realistic occupant filter inside.
/// The constructor is inlined at the callers; there is no custom drop.
pub struct InsideLotOccupantFilter {
    /// The lot's min corner (x, z).
    min_x: Cell<f32>,
    min_z: Cell<f32>,
    /// The lot's max corner (x, z).
    max_x: Cell<f32>,
    max_z: Cell<f32>,
    default_filter: DefaultOccupantFilter,
    realistic_filter: RealisticOccupantFilter,
}

impl InsideLotOccupantFilter {
    /// The inlined constructor: empty rectangle, the two filters with their defaults.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            min_x: Cell::new(0.0),
            min_z: Cell::new(0.0),
            max_x: Cell::new(0.0),
            max_z: Cell::new(0.0),
            default_filter: DefaultOccupantFilter::default(),
            realistic_filter: RealisticOccupantFilter::default(),
        })
    }

    /// The realistic occupant filter (its flags are set by the callers).
    pub fn realistic_filter(&self) -> &RealisticOccupantFilter {
        &self.realistic_filter
    }

    /// The rectangle.
    pub fn rect(&self) -> [f32; 4] {
        [self.min_x.get(), self.min_z.get(), self.max_x.get(), self.max_z.get()]
    }

    /// Sets the filter's bounds from the lot's bounding rectangle, converting cell corners to world positions.
    /// The minimum corner comes from (x1, y1) and the maximum from (x2 + 1, y2 + 1), so the far edge is included.
    /// Performs no null checks on the lot.
    pub fn set_lot(&self, lot: Option<&Rc<dyn LotInterface>>) {
        let lot = lot.expect("null cISC4Lot* (the original crashes)");
        let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let city = ctx().city();
        let (mut x, mut z) = (self.min_x.get(), self.min_z.get());
        city.cell_corner_to_position(r.x1, r.y1, &mut x, &mut z);
        self.min_x.set(x);
        self.min_z.set(z);
        let (mut x, mut z) = (self.max_x.get(), self.max_z.get());
        city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut x, &mut z);
        self.max_x.set(x);
        self.max_z.set(z);
    }
}

impl Object for InsideLotOccupantFilter {
    // Interface query: answers the serializable and occupant-filter interfaces as supported and rejects the rest.
    // Reference counting: AddRef increments the count; Release decrements it while above one, otherwise the value is dropped.
    // The count itself is not behaviour; the trait defaults supply the rest.
    framework::interfaces! { InsideLotOccupantFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for InsideLotOccupantFilter {
    /// Includes an occupant only if its position lies within the filter's x and z bounds (inclusive); a NaN coordinate fails.
    /// The default filter must also include it and, if so, the realistic filter too.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (x, z) = (pos[0], pos[2]);
        if !(x >= self.min_x.get()) {
            return false;
        }
        if !(z >= self.min_z.get() && self.max_x.get() >= x && self.max_z.get() >= z) {
            return false;
        }
        if !self.default_filter.is_occupant_included(occupant) {
            return false;
        }
        self.realistic_filter.is_occupant_included(occupant)
    }

    /// Includes every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }

    /// Includes every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for InsideLotOccupantFilter {
    /// Writes the filter's version tag (3) to the stream.
    /// Succeeds only if no stream error occurred.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(3);
        !ostream.get_error()
    }

    /// Reads the version tag and succeeds only if it equals 3 and no stream error occurred.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut v = 0u16;
        istream.get_uint16(&mut v);
        if v != 3 {
            return false;
        }
        !istream.get_error()
    }

    framework::gzclsid! {
        /// The occupant filter's class id.
        return crate::lot_developer::CLSID_OCCUPANT_FILTER
    }
}

// ---------------------------------------------------------------------------------------------
// LotImpl (R5-O0-05a: construction, Init/Shutdown, state and condition, populations, jobs,
// occupancy and capacities; the rest of the class is R5-O0-05b)
// ---------------------------------------------------------------------------------------------

/// The lot's class id is a fixed constant.
pub const CLSID_LOT: u32 = 0xc9bd_5d4a;
/// Message type posted when a lot's habitation state changes.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_LOT_STATE_CHANGED: u32 = -390_225_177i32 as u32;
/// Message type posted when a lot's condition changes.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_LOT_CONDITION_CHANGED: u32 = -375_702_195i32 as u32;
/// Building property the lot reads when updating whether it needs power.
pub const PROP_NEEDS_POWER_A: u32 = 0x2781_2852;
pub const PROP_NEEDS_POWER_B: u32 = 0x2781_2854;
/// Building property the lot reads for its job count.
pub const PROP_JOBS_KEYS: u32 = 0x2781_2841;
pub const PROP_JOBS_VALUES: u32 = 0x2781_2843;
/// Percentage value of zero.
const PERCENTAGE_ZERO: f32 = 0.0;
/// The float magic of the round-to-nearest of UpdateJobs/GetAvailableCapacity (1.5 * 2^23).
const ROUND_MAGIC: f32 = 12_582_912.0;
/// Bit pattern of the float 1.5 × 2^23, the magic constant used to round to nearest integer.
const ROUND_MAGIC_BITS: i32 = 0x4b40_0000;

/// `SL::spMS2` of the av_iface.
fn lot_ms2() -> Rc<dyn framework::message2::MessageServer2Interface> {
    ctx().ms2()
}

fn bds() -> Rc<dyn BuildingDevelopmentSimulatorInterface> {
    ctx().building_development_sim()
}

/// Finds a key in the populations' ordered map: the lowest entry not below the key, which must also not be above it.
fn map_find(m: &BTreeMap<u32, u16>, k: u32) -> Option<u16> {
    m.get(&k).copied()
}

/// Plain-data core of [`LotImpl`]: every field is owned data with no `Cell`, `RefCell` or COM pointer, so the whole
/// struct is `Send + Sync`. The shell keeps it behind one `RefCell` and only ever borrows it for a single access.
#[derive(Clone, Debug, PartialEq)]
pub struct LotState {
    /// A rectangle of four unsigned cell coordinates x1, z1, x2, z2 (inclusive cells). Held as 16 bits so a lot past
    /// cell 255 of a giant city keeps its place; the save stays 8 bits per coordinate until a lot needs more.
    pub rect: [u16; 4],
    pub altitude: f32,
    pub slope: f32,
    pub slope_at_construction: f32,
    /// The lot configuration id that the read step leaves for initialization.
    pub lot_configuration_id: u32,
    /// The simulation day of the last state change.
    pub state_change_day: u32,
    pub building_type: u32,
    /// A list of maps from unsigned int to unsigned short.
    pub populations: Vec<BTreeMap<u32, u16>>,
    /// A map from unsigned int to unsigned short.
    pub travel_populations: BTreeMap<u32, u16>,
    pub initialized: u8,
    pub flags: u8,
    pub location: [u16; 2],
    pub size: [u16; 2],
    pub facing: u8,
    /// The lot's habitation state.
    pub state: u8,
    /// The lot's building condition.
    pub condition: u8,
    pub zone_type: u8,
    /// The wealth type of the primary occupant.
    pub wealth: u8,
    /// The reason the lot was last vacated.
    pub vacate_reason: u8,
    /// 255 until initialization draws it from the shared random generator.
    pub traffic_random: u8,
}

impl LotState {
    /// The state of a freshly constructed lot: every field zero, except the traffic random, which waits at 255.
    pub fn new() -> Self {
        Self {
            rect: [0; 4],
            altitude: 0.0,
            slope: 0.0,
            slope_at_construction: 0.0,
            lot_configuration_id: 0,
            state_change_day: 0,
            building_type: 0,
            populations: Vec::new(),
            travel_populations: BTreeMap::new(),
            initialized: 0,
            flags: 0,
            location: [0; 2],
            size: [0; 2],
            facing: 0,
            state: 0,
            condition: 0,
            zone_type: 0,
            wealth: 0,
            vacate_reason: 0,
            traffic_random: 255,
        }
    }
}

impl Default for LotState {
    fn default() -> Self {
        Self::new()
    }
}

/// A lot: a property holder, serializable, and traffic source, reference-counted through an Rc.
/// Allocations use a block of [`LOT_ALLOCATOR_SIZE`] bytes from the fixed-size allocator.
/// Dropping it releases the trip list, travel map, populations and the two shared references its fields hold.
pub struct LotImpl {
    /// Self handle: `rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The reference count.
    ref_count: framework::refcount::RefCount,
    /// The property holder base, with its vector stored inside it.
    pub holder: Rc<PropertyHolder>,
    /// Plain-data lot state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<LotState>,
    pub lot_configuration: RefCell<Option<Rc<dyn LotConfigurationInterface>>>,
    /// Road access per building purpose type: whether each purpose is accessible by road.
    /// Read by the other crates' tests and tools as a plain cell, so it stays a field of the shell.
    pub road_access: RefCell<BTreeMap<u32, bool>>,
    /// The lot's reference to its business unit.
    /// Setting it takes a reference; loading hands over the reference the reader returned, so lots keep a unit alive after a load.
    /// Shutdown clears it and drops the reference, which also breaks the unit-lot reference cycle.
    pub unit: RefCell<Option<Rc<dyn BusinessUnitInterface>>>,
    pub travel_designate: RefCell<Option<Rc<dyn LotInterface>>>,
    /// Travel jobs by wealth 1..3. Written by the other crates' tests as a plain cell, so it stays a field of the shell.
    pub travel_jobs: Cell<[f32; 3]>,
    /// A list of trip data, shared: `GetTripDataList` hands it out for pushing.
    pub trip_data: Rc<RefCell<Vec<Rc<TripData>>>>,
    /// Taken when the lot is built (copies included): orders the lot among the others in the
    /// game's lot sets ([`LotInterface::creation_serial`]).
    creation_serial: u64,
}

/// Generates the by-value getter and the `put_` setter of every plain `Copy` field of the state, so no borrow
/// guard ever escapes a call.
macro_rules! lot_state_accessors {
    ($($f:ident, $put:ident: $ty:ty;)*) => {
        impl LotImpl {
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
impl LotImpl {
    /// The per-purpose population maps. The guard must be dropped before any other state accessor is called.
    pub fn populations(&self) -> std::cell::Ref<'_, Vec<BTreeMap<u32, u16>>> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.populations)
    }
    /// The per-purpose population maps, mutably. The guard must be dropped before any other state accessor is called.
    pub fn populations_mut(&self) -> std::cell::RefMut<'_, Vec<BTreeMap<u32, u16>>> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.populations)
    }
    /// The travel population map. The guard must be dropped before any other state accessor is called.
    pub fn travel_populations(&self) -> std::cell::Ref<'_, BTreeMap<u32, u16>> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.travel_populations)
    }
    /// The travel population map, mutably. The guard must be dropped before any other state accessor is called.
    pub fn travel_populations_mut(&self) -> std::cell::RefMut<'_, BTreeMap<u32, u16>> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.travel_populations)
    }
}

lot_state_accessors! {
    rect, put_rect: [u16; 4];
    altitude, put_altitude: f32;
    slope, put_slope: f32;
    slope_at_construction, put_slope_at_construction: f32;
    lot_configuration_id, put_lot_configuration_id: u32;
    state_change_day, put_state_change_day: u32;
    building_type, put_building_type: u32;
    initialized, put_initialized: u8;
    flags, put_flags: u8;
    location, put_location: [u16; 2];
    size, put_size: [u16; 2];
    facing, put_facing: u8;
    state, put_state: u8;
    condition, put_condition: u8;
    zone_type, put_zone_type: u8;
    wealth, put_wealth: u8;
    vacate_reason, put_vacate_reason: u8;
    traffic_random, put_traffic_random: u8;
}

impl LotImpl {
    /// Grows the population list to at least `len` maps, so a profile with more maps than the saved lot (for example after plugins changed) never indexes past the end.
    fn ensure_population_slots(&self, len: usize) {
        let mut pops = self.populations_mut();
        if pops.len() < len {
            pops.resize(len, BTreeMap::new());
        }
    }

    fn blank(me: &Weak<Self>, holder: PropertyHolder) -> Self {
        Self {
            creation_serial: framework::libcxx::next_creation_serial(),
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            holder: Rc::new(holder),
            st: RefCell::new(LotState::new()),
            lot_configuration: RefCell::new(None),
            road_access: RefCell::new(BTreeMap::new()),
            unit: RefCell::new(None),
            travel_designate: RefCell::new(None),
            travel_jobs: Cell::new([0.0; 3]),
            trip_data: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// Creates a lot with every field zero, except the last field, which starts at 255.
    /// The 255 marks that no random value has been drawn yet; Init draws one.
    pub fn new_default() -> Rc<Self> {
        Rc::new_cyclic(|me| Self::blank(me, PropertyHolder::new()))
    }

    /// Creates a lot from its corner, size and facing. The rectangle is built with u16 arithmetic.
    /// The location and size depend on the facing: 0 uses (x2, z) and (w, d); 1 uses (x2, z2) and (d, w); 2 uses (x1, z2) and (w, d); 3 uses (x1, z1) and (d, w); any other facing leaves them zero.
    /// The zone type is looked up for the location, with (0, 0) for an unknown facing.
    /// The vacate reason is set to 0 here; it is not left uninitialised.
    pub fn new(x: i32, z: i32, width: i32, depth: i32, facing: i32) -> Rc<Self> {
        let lot = Rc::new_cyclic(|me| Self::blank(me, PropertyHolder::new()));
        let (x, z, w, d) = (x.trunc::<u16>(), z.trunc::<u16>(), width.trunc::<u16>(), depth.trunc::<u16>());
        let x2 = x.wrapping_add(w).wrapping_add(u16::MAX);
        let z2 = z.wrapping_add(d).wrapping_add(u16::MAX);
        lot.put_rect([x, z, x2, z2]);
        lot.put_facing(facing.trunc::<u8>());
        let loc = match facing.trunc::<u8>() {
            0 => Some(([x2, z], [w, d])),
            1 => Some(([x2, z2], [d, w])),
            2 => Some(([x, z2], [w, d])),
            3 => Some(([x, z], [d, w])),
            _ => None,
        };
        let (lx, lz) = match loc {
            Some((l, s)) => {
                lot.put_location(l);
                lot.put_size(s);
                (l[0], l[1])
            }
            None => (0, 0),
        };
        let zm = ctx().zone_manager();
        lot.put_zone_type(zm.get_zone_type(i32::from(lx), i32::from(lz)).trunc::<u8>());
        lot
    }

    /// Whether any cell coordinate of the lot is above 255, so the save needs the wide (version 9) layout.
    fn needs_wide_cells(&self) -> bool {
        let over = |v: &u16| *v > u16::from(u8::MAX);
        self.rect().iter().any(over) || self.location().iter().any(over) || self.size().iter().any(over)
    }

    /// Creates a copy of another lot, copying its property holder state, configuration reference, populations, travel map, and state fields.
    /// The road-access map, unit, travel designate and trip list start empty.
    pub fn new_copy(o: &LotImpl) -> Rc<Self> {
        let lot = Rc::new_cyclic(|me| Self::blank(me, PropertyHolder::copy_from(&o.holder)));
        lot.put_rect(o.rect());
        lot.put_altitude(o.altitude());
        lot.put_slope(o.slope());
        lot.put_slope_at_construction(o.slope_at_construction());
        lot.put_lot_configuration_id(o.lot_configuration_id());
        *lot.lot_configuration.borrow_mut() = o.lot_configuration.borrow().clone();
        lot.put_state_change_day(o.state_change_day());
        lot.put_building_type(o.building_type());
        *lot.populations_mut() = o.populations().clone();
        *lot.travel_populations_mut() = o.travel_populations().clone();
        lot.travel_jobs.set(o.travel_jobs.get());
        lot.put_initialized(o.initialized());
        lot.put_flags(o.flags());
        lot.put_location(o.location());
        lot.put_size(o.size());
        lot.put_facing(o.facing());
        lot.put_state(o.state());
        lot.put_condition(o.condition());
        lot.put_zone_type(o.zone_type());
        lot.put_wealth(o.wealth());
        lot.put_vacate_reason(o.vacate_reason());
        lot.put_traffic_random(o.traffic_random());
        lot
    }

    fn rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4Lot outside its Rc")
    }

    fn sim_day() -> u32 {
        let sim = ctx().simulator();
        sim.get_sim_date().expect("GetSimDate null (the original does not check)").day_number()
    }

    /// The copy of the lot SetState/SetCondition hand to the message (`new LotImpl(*this)`).
    fn message_copy(&self) -> Rc<dyn LotInterface> {
        LotImpl::new_copy(self)
    }

    /// Recomputes the primary occupant's wealth. With no building type, wealth is set to 0.
    /// Otherwise, with a profile purpose, the occupancy by developer type is consulted: wealth becomes the profile's top wealth unless the current wealth's developer type is already occupied.
    /// Then, from the top wealth down to 1, the wealth whose developer type has the largest share wins; a choice must be strictly larger to replace the current one.
    pub fn update_primary_occupant_wealth(&self) {
        let bt = LotInterface::get_building_type(self, false);
        if bt == 0 {
            self.put_wealth(0);
            return;
        }
        let bds = bds();
        let profile = bds.get_building_profile(bt.cast_unsigned());
        if profile.purpose == 0 {
            return;
        }
        let mut occ: BTreeMap<u32, Percentage> = BTreeMap::new();
        LotInterface::get_occupancy_by_type(self, &mut occ);
        let w = self.wealth();
        let mut keep = false;
        if w != 0 {
            let dt = bds.get_developer_type(
                BuildingOccupant_PurposeType(profile.purpose),
                BuildingOccupant_WealthType(u32::from(w)),
            );
            keep = occ.contains_key(&dt.0);
        }
        if !keep {
            self.put_wealth(profile.wealth.trunc::<u8>());
        }
        let mut level = profile.wealth.cast_signed();
        if level <= 0 {
            return;
        }
        let mut best = PERCENTAGE_ZERO;
        loop {
            let dt = bds.get_developer_type(
                BuildingOccupant_PurposeType(profile.purpose),
                BuildingOccupant_WealthType(level.cast_unsigned()),
            );
            if let Some(v) = occ.get(&dt.0) {
                let v = v.0;
                if v > best {
                    self.put_wealth(level.trunc::<u8>());
                    best = v;
                }
            }
            let more = level > 1;
            level -= 1;
            if !more {
                break;
            }
        }
    }

    /// Sets the needs-power flag. Only lots in states 3 and 4 with a building type can need power.
    /// With a profile purpose, the lot's growth stage must exceed the power supply cap of the profile's developer, compared as bytes.
    /// The building must not have a nonzero 0x27812852 value and must have a nonzero 0x27812854 value (variant).
    /// The building reference is released once it is no longer needed.
    pub fn update_needs_power(&self) {
        let st = LotInterface::get_state(self).0;
        let mut needs = false;
        if st.wrapping_sub(3) <= 1 {
            let bt = LotInterface::get_building_type(self, false);
            if bt != 0 {
                let bds = bds();
                let building = LotInterface::get_building(self);
                let profile = bds.get_building_profile(bt.cast_unsigned());
                let go = if profile.purpose == 0 {
                    needs = true;
                    true
                } else {
                    let dev = bds.get_developer(
                        BuildingOccupant_PurposeType(profile.purpose),
                        BuildingOccupant_WealthType(profile.wealth),
                    );
                    let lc = LotInterface::get_lot_configuration(self);
                    match (dev, lc) {
                        (Some(dev), Some(lc)) => {
                            let stage = lc.get_growth_stage().trunc::<u8>();
                            let cap = dev.get_power_supply_cap().trunc::<u8>();
                            needs = stage > cap;
                            true
                        }
                        _ => false,
                    }
                };
                if go && let Some(b) = building.filter(|_| needs) {
                    let holder = b
                        .as_occupant()
                        .as_property_holder()
                        .expect("AsPropertyHolder null (the original does not check)");
                    needs = match holder.get_property(PROP_NEEDS_POWER_A) {
                        None => true,
                        Some(p) => p.get_property_value_mut().as_uint32_2() == 0,
                    };
                    match holder.get_property(PROP_NEEDS_POWER_B) {
                        None => needs = false,
                        Some(p) => {
                            if p.get_property_value_mut().as_uint32_2() == 0 {
                                needs = false;
                            }
                        }
                    }
                }
            }
        }
        let f = self.flags();
        self.put_flags(if needs { f | 8 } else { f & 0xf7 });
    }

    /// Updates each wealth's max trip capacity from the travel job counts of trip types 0, 1 and 2, each rounded to nearest.
    /// All three counts are compared against the traffic sim's capacity for wealth 0. A known bug (B0438), kept in deterministic mode: a $$/$$$ count within 10% of the $ capacity never writes its own capacity, so it stays 0 or stale.
    /// The rule `trip_capacity_wealth_source` picks the capacity each wealth reads when a mod set it ([`crate::extension::trip_capacity_wealth_source`]).
    /// Does nothing without a traffic sim.
    pub fn update_jobs(&self) {
        let Some(ts) = ctx().try_traffic_sim() else { return };
        let holder: Rc<dyn PropertyHolderInterface> = self.holder.clone();
        let jobs = self.travel_jobs.get();
        // B0414: the wealth whose capacity each wealth reads (the rule's, the community fix's own wealth, or wealth 0).
        let source = crate::extension::with_rules(|rules| crate::extension::trip_capacity_wealth_source(rules, false));
        for (kind, v) in jobs.iter().enumerate() {
            let want = ((v + ROUND_MAGIC).to_bits().cast_signed()).wrapping_sub(ROUND_MAGIC_BITS);
            let read_from = source.get(kind).map_or(0, |&wealth| u32::from(wealth));
            let cur = ts.get_max_trip_capacity(Some(&holder), read_from);
            if want == cur {
                continue;
            }
            let d = want.wrapping_sub(cur);
            let larger = (if want >= cur { want } else { cur }).to_f32_lossy();
            let ratio = (if d > 0 { d } else { d.wrapping_neg() }).to_f32_lossy() / larger;
            if ratio > 0.1f32 {
                ts.set_max_trip_capacity(Some(&holder), kind.trunc::<u32>(), want.cast_unsigned());
            }
        }
    }
}

impl Object for LotImpl {
    // Interface query: answers the serializable and lot interfaces as supported and rejects the rest.
    // Reference counting: AddRef increments; Release decrements while the count is at least 2. Otherwise it runs Shutdown, drops the value and returns 0.
    // The memory belongs to the owner's Rc, so only Shutdown runs here.
    // The concrete `LotImpl` type gives typed access to the lot's fields when a `LotInterface` must be downcast.
    framework::interfaces! { LotImpl [ref_count => LotInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn LotInterface,
        struct LotImpl,
    } }
}

/// Port-defined interface id for the concrete lot type; the lot's interface query does not answer it.
pub const IID_LOT_CLASS: u32 = 0x4353_4c54;

impl framework::object::InterfaceId for LotImpl {
    const IID: u32 = IID_LOT_CLASS;
}
framework::role_slot!(LotImpl);

impl Serializable for LotImpl {
    /// Serializes the lot as version 8 (version 9, with 16-bit cell coordinates, only when a coordinate is above 255): the configuration's id (0 if none), flags, bounding rect, location, size, facing, floats and bytes.
    /// Then the unit and travel designate, the populations (count as u8, each map's size as u8, then u32 key and u16 value in key order), the travel map, the travel jobs, the property holder, and the trip count (u32) followed by each trip, stopping at the first failed write.
    /// Finally the last field; succeeds if no stream error occurred.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(if self.needs_wide_cells() { LOT_VERSION_WIDE } else { LOT_VERSION });
        let id = self.lot_configuration.borrow().as_ref().map_or(0, |lc| lc.get_id().cast_unsigned());
        ostream.set_uint32(id);
        ostream.set_uint8(self.flags());
        let wide = self.needs_wide_cells();
        write_rect(ostream, &self.rect(), wide);
        let [lx, lz] = self.location();
        write_cell(ostream, lx, wide);
        write_cell(ostream, lz, wide);
        ostream.set_float32(self.altitude());
        ostream.set_float32(self.slope_at_construction());
        ostream.set_float32(self.slope());
        let [sx, sz] = self.size();
        write_cell(ostream, sx, wide);
        write_cell(ostream, sz, wide);
        ostream.set_uint8(self.facing());
        ostream.set_uint8(self.state());
        ostream.set_uint8(self.condition());
        ostream.set_uint8(self.zone_type());
        ostream.set_uint8(self.wealth());
        ostream.set_uint32(self.state_change_day());
        ostream.set_uint32(self.building_type());
        ostream.set_uint8(self.vacate_reason());
        let s = ostream;
        let unit = self.unit.borrow().clone();
        write_serializable_rc(s, unit.as_ref());
        let td = self.travel_designate.borrow().clone();
        write_serializable_rc(s, td.as_ref());
        {
            let pops = self.populations();
            ostream.set_uint8(pops.len().trunc::<u8>());
            for m in pops.iter() {
                ostream.set_uint8(m.len().trunc::<u8>());
                for (&k, &v) in m {
                    ostream.set_uint32(k);
                    ostream.set_uint16(v);
                }
            }
            let tp = self.travel_populations();
            ostream.set_uint8(tp.len().trunc::<u8>());
            for (&k, &v) in tp.iter() {
                ostream.set_uint32(k);
                ostream.set_uint16(v);
            }
        }
        let tj = self.travel_jobs.get();
        ostream.set_float32(tj[0]);
        ostream.set_float32(tj[1]);
        ostream.set_float32(tj[2]);
        self.holder.write(ostream);
        let trips = self.trip_data.borrow().clone();
        ostream.set_uint32(trips.len().trunc::<u32>());
        for t in &trips {
            if !t.write(ostream) {
                return false;
            }
        }
        ostream.set_uint8(self.traffic_random());
        !ostream.get_error()
    }
    /// Deserializes the lot, setting the configuration flag bit first; a version above 9 is rejected.
    /// Older versions read fewer fields: up to version 5 the rect, location and size are read as u8s from wider integers, and several bools (vertices locked, power, historical) are read.
    /// The unit is read without taking an extra reference; the travel designate is read after releasing the old one.
    /// Populations and the travel map are resized and filled from their counts. Trips are read from version 7 and appended without clearing; the last field is read from version 8.
    /// Succeeds if no stream error occurred.
    /// A trip record of version below 2 leaves one field at 0, rather than carrying over a stale value from the previous record.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }
    framework::gzclsid! {
        /// The lot's class id.
        return CLSID_LOT
    }
}

impl LotInterface for LotImpl {
    fn creation_serial(&self) -> u64 {
        self.creation_serial
    }
    /// Returns the lot as a property holder.
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    /// Returns the lot as a traffic source.
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        Some(self.rc())
    }

    /// Initialises the lot once: on the first call it clears the travel jobs and sets the altitude to the terrain height at the centre, then marks it initialised.
    /// If the last field is 255, it draws a random value below 100.
    /// If the lot has a stored configuration id (set by a save read), the current configuration is replaced by the one the manager
    /// returns for that id and the id is cleared. Without a stored id the configuration is kept, so initialising a loaded lot again
    /// (the lot manager does it once per covered cell) leaves its configuration in place.
    fn init(&self) -> bool {
        if self.initialized() == 0 {
            self.travel_jobs.set([0.0; 3]);
            let terrain = ctx().terrain();
            let mut c = [0.0f32; 3];
            LotInterface::get_center(self, &mut c);
            let alt = terrain.get_altitude(c[0], c[2]);
            LotInterface::set_altitude(self, alt);
            self.put_initialized(1);
        }
        if self.traffic_random() == 255 {
            let r = RANDOM.lock().unwrap().random_uint32_uniform(100);
            self.put_traffic_random(r.trunc::<u8>());
        }
        let id = self.lot_configuration_id();
        if id != 0 {
            drop(self.lot_configuration.borrow_mut().take());
            let mgr = ctx().lot_configuration_manager();
            let lc = mgr.get_lot_configuration(id);
            *self.lot_configuration.borrow_mut() = lc;
            self.put_lot_configuration_id(0);
        }
        true
    }

    /// Reports whether the lot has been initialized.
    fn is_initialized(&self) -> bool {
        self.initialized() != 0
    }

    /// Shuts the lot down, but only if it is initialized: clears the initialized flag, clears both populations and the travel map, releases the lot configuration and travel designate, and removes this lot from its business unit, then clears the unit link.
    fn shutdown(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.put_initialized(0);
        self.populations_mut().clear();
        self.travel_populations_mut().clear();
        drop(self.lot_configuration.borrow_mut().take());
        drop(self.travel_designate.borrow_mut().take());
        let unit = self.unit.borrow_mut().take();
        if let Some(u) = unit {
            let me: Rc<dyn LotInterface> = self.rc();
            u.remove(Some(&me));
        }
        true
    }

    /// Clears the flags and then restores the previous value, which re-levels the terrain under a lot whose bit 0 is set.
    fn post_city_init(&self) {
        let old = self.flags();
        self.put_flags(0);
        self.set_flags(i32::from(old.cast_signed()));
    }

    /// Returns the lot's configuration, if any.
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        self.lot_configuration.borrow().clone()
    }

    /// Sets the lot configuration. Does nothing if it is already the same object; otherwise takes a reference to the new one, stores it, and releases the old one.
    fn set_lot_configuration(&self, lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>) {
        let same = match (&*self.lot_configuration.borrow(), lot_configuration) {
            (Some(o), Some(n)) => std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(n)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.lot_configuration.borrow_mut(), lot_configuration.cloned());
        drop(old);
    }

    /// Returns the first object in the lot configuration whose position, as reported by the lot developer, lies within 0.1 of the occupant's position in both x and z.
    fn get_lot_configuration_object(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<LotConfigObject>> {
        let lc = self.lot_configuration.borrow().clone()?;
        let count = lc.get_lot_configuration_object_count().trunc::<u32>();
        let objects = lc.get_lot_configuration_object_array();
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let me: Rc<dyn LotInterface> = self.rc();
        let dev = ctx().lot_developer();
        for i in 0..count {
            let obj = objects[i as usize].clone();
            let mut at = [0.0f32; 3];
            let mut unused = 0i32;
            dev.get_position_for_lot_configuration_object(Some(&me), Some(&lc), &obj, &mut at, &mut unused);
            if (at[0] - pos[0]).abs() < 0.1f32 && (at[2] - pos[2]).abs() < 0.1f32 {
                return Some(obj);
            }
        }
        None
    }

    /// Returns the lot's flags.
    fn get_flags(&self) -> i32 {
        i32::from(self.flags())
    }

    /// Stores the flags. When bit 0 changes and a terrain view exists, levels every cell of the lot's rect (x outer, z inner) at the lot's altitude if bit 0 is now set, or un-levels them otherwise.
    fn set_flags(&self, flags: i32) {
        let old = self.flags();
        self.put_flags(flags.trunc::<u8>());
        if (old ^ flags.trunc::<u8>()) & 1 == 0 {
            return;
        }
        let Some(tv) = ::av_lib::sl_accessor::terrain_view() else { return };
        let [x1, z1, x2, z2] = self.rect();
        let level = self.flags() & 1 != 0;
        for x in i32::from(x1)..=i32::from(x2) {
            for z in i32::from(z1)..=i32::from(z2) {
                if level {
                    tv.level_cell(x, z, self.altitude());
                } else {
                    tv.remove_cell_levelling(x, z);
                }
            }
        }
    }

    /// Fills the given rect with the lot's stored bounding coordinates.
    fn get_bounding_rect(&self, out_rect: &mut GridRect<i32>) {
        let [x1, z1, x2, z2] = self.rect();
        *out_rect = GridRect { x1: i32::from(x1), y1: i32::from(z1), x2: i32::from(x2), y2: i32::from(z2) };
    }

    /// Writes the lot's centre into the output array: x and z are the midpoints between the lot's start edge (cell × 16) and its far edge (last cell × 16 + 16); the third element is the altitude.
    fn get_center(&self, out_center: &mut [f32; 3]) {
        let [x1, z1, x2, z2] = self.rect();
        let x = (i32::from(x2) * 16 + 16).to_f32_lossy() + (i32::from(x1) * 16).to_f32_lossy();
        let z = (i32::from(z2) * 16 + 16).to_f32_lossy() + (i32::from(z1) * 16).to_f32_lossy();
        out_center[0] = x * 0.5f32;
        out_center[1] = self.altitude();
        out_center[2] = z * 0.5f32;
    }

    /// Returns the lot's altitude.
    fn get_altitude(&self) -> f32 {
        self.altitude()
    }

    /// Sets the altitude. Only when it changes by more than 0.001 is the new value stored, along with the slope reported by the lot developer for this lot.
    fn set_altitude(&self, new_altitude: f32) {
        let d = (new_altitude - self.altitude()).abs();
        if f64::from(d) > 0.001 {
            self.put_altitude(new_altitude);
            let ld = bds().get_lot_developer().expect("GetLotDeveloper null (the original does not check)");
            let me: Rc<dyn LotInterface> = self.rc();
            let slope = ld.get_lot_slope(Some(&me), false);
            self.put_slope_at_construction(slope);
            self.put_slope(slope);
        }
    }

    /// Returns the lot's slope.
    fn get_slope(&self) -> f32 {
        self.slope()
    }
    /// Returns the slope recorded when the lot was constructed.
    fn get_slope_at_time_of_construction(&self) -> f32 {
        self.slope_at_construction()
    }

    /// Recomputes the slope from the lot developer and stores it.
    fn update_slope(&self) {
        let ld = bds().get_lot_developer().expect("GetLotDeveloper null (the original does not check)");
        let me: Rc<dyn LotInterface> = self.rc();
        self.put_slope(ld.get_lot_slope(Some(&me), false));
    }

    /// Writes the lot's location into the two outputs.
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) {
        let [x, z] = self.location();
        *out_x = i32::from(x);
        *out_z = i32::from(z);
    }
    /// Writes the lot's size into the two outputs.
    fn get_size(&self, out_width: &mut u8, out_depth: &mut u8) {
        let [w, d] = self.size();
        *out_width = u8::try_from(w).unwrap_or(u8::MAX);
        *out_depth = u8::try_from(d).unwrap_or(u8::MAX);
    }
    /// Returns the lot's facing.
    fn get_facing(&self) -> i32 {
        i32::from(self.facing())
    }
    /// Sets the facing, keeping only the low byte.
    fn set_facing(&self, new_facing: i32) {
        self.put_facing(new_facing.trunc::<u8>());
    }
    /// Returns the business unit attached to the lot, if any.
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        self.unit.borrow().clone()
    }
    /// Attaches a business unit to the lot. Does nothing if it is already the same unit; otherwise releases the old unit, stores the new one, and takes a reference to it.
    fn set_unit(&self, business_unit: Option<&Rc<dyn BusinessUnitInterface>>) {
        let same = match (&*self.unit.borrow(), business_unit) {
            (Some(o), Some(n)) => std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(n)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.unit.borrow_mut() = business_unit.cloned();
    }
    /// Reports whether the lot has job access: the traffic simulator's connected destination count is checked for destination 0, then 1, and true is returned at the first nonzero count.
    fn has_job_access(&self) -> bool {
        let ts = ctx().traffic_sim();
        let me: Rc<dyn LotInterface> = self.rc();
        let mut i = 0i32;
        loop {
            if ts.get_connected_destination_count(Some(&me), i) != 0 {
                return true;
            }
            i += 1;
            if i != 1 {
                return false;
            }
        }
    }
    /// Reports whether the lot has road access, checked for purpose 0.
    fn has_road_access(&self) -> bool {
        LotInterface::has_organic_road_access(self, BuildingOccupant_PurposeType(0))
    }
    /// Reports organic road access for a purpose. For purpose 0 it returns true if the cached general road access is set, or if general road access can be calculated and holds; otherwise false. For any other purpose it uses the cached per-purpose result, calculating it if not yet cached.
    fn has_organic_road_access(&self, purpose_type: BuildingOccupant_PurposeType) -> bool {
        let base = self.road_access.borrow().get(&0).copied();
        match base {
            Some(true) => return true,
            Some(false) => {}
            None => {
                if self.calculate_road_access() {
                    return true;
                }
            }
        }
        if purpose_type.0 == 0 {
            return false;
        }
        let cached = self.road_access.borrow().get(&purpose_type.0).copied();
        if let Some(v) = cached {
            return v;
        }
        self.calculate_organic_road_access(purpose_type)
    }
    /// Recalculates road access: first general road access, then organic road access for every nonzero purpose recorded in the cache, in key order.
    fn update_road_access(&self) {
        self.calculate_road_access();
        let mut cur = self.road_access.borrow().keys().next().copied();
        while let Some(k) = cur {
            if k != 0 {
                self.calculate_organic_road_access(BuildingOccupant_PurposeType(k));
            }
            cur = self
                .road_access
                .borrow()
                .range((std::ops::Bound::Excluded(k), std::ops::Bound::Unbounded))
                .next()
                .map(|(&k, _)| k);
        }
    }
    /// Returns the lot's zone type.
    fn get_zone_type(&self) -> i32 {
        i32::from(self.zone_type())
    }
    /// Recomputes the zone type from the zone manager using the lot's location, storing the low byte.
    fn update_zone_type(&self) {
        let [x, z] = self.location();
        let zm = ctx().zone_manager();
        self.put_zone_type(zm.get_zone_type(i32::from(x), i32::from(z)).trunc::<u8>());
    }
    /// Returns the lot's habitation state.
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(u32::from(self.state()))
    }

    /// Sets the habitation state together with the wealth and vacate reason. Does nothing if the state is unchanged. Otherwise stores the new state and today's day number. Leaving the construction state with a building type returns that profile's construction resources to the lot; entering the occupied state (3) with a building type fills the population with the profile developer's capacity. Entering state 2 with a building type takes the profile's population maps with all values zero; state 4 records the vacate reason; every state other than 2 and 3 zeroes the population values. Then it updates the primary occupant wealth (the passed wealth when entering 2 or 3 with a nonzero value, which is also stored as the lot's wealth), updates whether the lot needs power, and posts a state-change message with the lot, old state, new state, building type and wealth.
    fn set_state(
        &self,
        habitation_state: Lot_HabitationState,
        wealth_type: BuildingOccupant_WealthType,
        vacate_reason: Lot_VacateReason,
    ) {
        let old = self.state();
        if u32::from(old) == habitation_state.0 {
            return;
        }
        self.put_state(habitation_state.0.trunc::<u8>());
        self.put_state_change_day(Self::sim_day());
        let bt = self.building_type();
        if old == 2 && bt != 0 {
            let bds = bds();
            let profile = bds.get_building_profile(bt);
            if profile.purpose != 0 {
                bds.release_construction_resources(profile.word_8.trunc::<u16>());
                if self.state() == 3 {
                    let dt = bds.get_developer_type(
                        BuildingOccupant_PurposeType(profile.purpose),
                        BuildingOccupant_WealthType(profile.wealth),
                    );
                    let cap = LotInterface::get_capacity_by_developer_type(self, dt, true).trunc::<u16>();
                    LotInterface::set_population(self, dt, cap);
                }
            }
        }
        if self.state() == 4 {
            self.put_vacate_reason(vacate_reason.0.trunc::<u8>());
        } else if self.state() == 2 {
            let bt = LotInterface::get_building_type(self, true);
            if bt != 0 {
                let bds = bds();
                self.populations_mut().clear();
                let profile = bds.get_building_profile(bt.cast_unsigned());
                let fresh: Vec<BTreeMap<u32, u16>> =
                    profile.lookup_maps.iter().map(|m| m.keys().map(|&k| (k, 0u16)).collect()).collect();
                self.populations_mut().extend(fresh);
            }
        }
        if self.state() & 0xfe != 2 {
            for m in self.populations_mut().iter_mut() {
                for v in m.values_mut() {
                    *v = 0;
                }
            }
        }
        let mut wealth = self.wealth();
        self.update_primary_occupant_wealth();
        let new_state = self.state();
        let after = self.wealth();
        let was_live = old & 0xfe == 2;
        let is_live = new_state & 0xfe == 2;
        let changed = is_live ^ was_live;
        if !changed {
            wealth = after;
        }
        if is_live && changed {
            if wealth_type.0 == 0 {
                wealth = after;
            } else {
                self.put_wealth(wealth_type.0.trunc::<u8>());
                wealth = wealth_type.0.trunc::<u8>();
            }
        }
        self.update_needs_power();
        let copy = self.message_copy();
        lot_ms2().post(
            &msg::LotStateChanged {
                lot: Some(copy),
                old_state: u32::from(old),
                data2: u32::from(new_state),
                data3: self.building_type(),
                data4: u32::from(wealth),
            },
            false,
        );
    }

    /// Returns the building condition.
    fn get_condition(&self) -> Lot_BuildingCondition {
        Lot_BuildingCondition(u32::from(self.condition()))
    }

    /// Sets the building condition. Does nothing if unchanged. Otherwise stores it; in habitation state 4 it also stores today's day number, and it posts a condition-change message with the lot, old condition, new condition and building type.
    fn set_condition(&self, building_condition: Lot_BuildingCondition) {
        let old = self.condition();
        if u32::from(old) == building_condition.0 {
            return;
        }
        self.put_condition(building_condition.0.trunc::<u8>());
        if self.state() == 4 {
            self.put_state_change_day(Self::sim_day());
        }
        let copy = self.message_copy();
        lot_ms2().post(
            &msg::LotConditionChanged {
                lot: Some(copy),
                old_condition: u32::from(old),
                data2: u32::from(self.condition()),
                data3: self.building_type(),
            },
            false,
        );
    }

    /// Reports whether the lot is in the livable state (3).
    fn is_in_livable_state(&self) -> bool {
        self.state() == 3
    }
    /// Reports whether the lot has capacity, which is the case in states 2 and 3.
    fn has_capacity(&self) -> bool {
        self.state() & 0xfe == 2
    }
    /// Reports whether the lot is in a demolishable state: 2, 3, 4 or 6.
    fn is_in_demolishable_state(&self) -> bool {
        let s = self.state();
        s.wrapping_sub(2) < 3 || s == 6
    }

    /// Returns the number of days since the last state change: zero if no change has been recorded, otherwise today's day number minus the recorded day.
    fn get_days_since_last_state_change(&self) -> i32 {
        let day = self.state_change_day();
        if day == 0 {
            return 0;
        }
        Self::sim_day().wrapping_sub(day).cast_signed()
    }

    /// Returns the occupant wealth.
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(u32::from(self.wealth()))
    }
    /// Sums the land value over every cell of the lot's bounding rect, z outer and x inner, as a u64.
    fn get_land_value(&self) -> u64 {
        let [x1, z1, x2, z2] = self.rect();
        if z1 > z2 {
            return 0;
        }
        let lv = ctx().land_value_sim();
        let mut sum = 0u64;
        for z in z1..=z2 {
            if x1 <= x2 {
                for x in x1..=x2 {
                    sum = sum.wrapping_add(u64::from(lv.get_land_value(i32::from(z), i32::from(x))));
                }
            }
        }
        sum
    }
    /// Reports whether the lot is marked historical (flag bit 5).
    fn is_historical(&self) -> bool {
        self.flags() & 0x20 != 0
    }
    /// Sets or clears the historical mark (flag bit 5).
    fn set_historical(&self, historical: bool) {
        let f = self.flags();
        self.put_flags(if historical { f | 0x20 } else { f & 0xdf });
    }
    /// Returns the reason the lot was vacated.
    fn get_vacate_reason(&self) -> Lot_VacateReason {
        Lot_VacateReason(i32::from(self.vacate_reason()) as _)
    }

    /// Returns the stored building type when one is set, or when the caller did not ask for the configuration's type. Otherwise returns 0 when there is no lot configuration or the lot is in state 6, and otherwise the configuration's slot-3 value.
    fn get_building_type(&self, use_configuration: bool) -> i32 {
        let bt = self.building_type().cast_signed();
        if bt != 0 || !use_configuration {
            return bt;
        }
        let lc = self.lot_configuration.borrow().clone();
        match lc {
            Some(lc) if self.state() != 6 => lc.get_id(),
            _ => 0,
        }
    }

    /// Stores the building type and clears the companion field.
    fn set_building_type(&self, building_type: u32) {
        self.put_building_type(building_type);
        self.put_wealth(0);
    }
    /// Returns the lot's building occupant, or none without a building type. Otherwise returns the first occupant of the lot's rect with the building occupant type, as a building occupant interface. Reference counting is handled by Rc.
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        if self.building_type() == 0 {
            return None;
        }
        let [x1, z1, x2, z2] = self.rect();
        let om = ctx().occupant_manager();
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        if !om.get_first_occupant_by_standard_city_cells(
            &mut occ,
            Some(&[i32::from(x1), i32::from(z1)]),
            Some(&[i32::from(x2), i32::from(z2)]),
            BUILDING_OCCUPANT_TYPE,
        ) {
            return None;
        }
        let occ = occ.expect("GetFirstOccupantByStandardCityCells true with a null occupant (the original crashes)");
        occ.as_building_occupant()
    }
    /// Collects all occupants inside the lot into the list, using an inside-lot filter bound to this lot and querying the occupant manager for any type in the lot's rect. The filter is released afterwards.
    fn get_lot_occupants(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        let [x1, z1, x2, z2] = self.rect();
        let filter = InsideLotOccupantFilter::new();
        let me: Rc<dyn LotInterface> = self.rc();
        filter.set_lot(Some(&me));
        let om = ctx().occupant_manager();
        let f: Rc<dyn OccupantFilterInterface> = filter.clone();
        om.get_occupants_by_standard_city_cells_filter(
            out_occupants,
            Some(&[i32::from(x1), i32::from(z1)]),
            Some(&[i32::from(x2), i32::from(z2)]),
            Some(&f),
            u32::MAX,
        );
    }

    /// Returns 0 without a building type. Otherwise returns the capacity for the wealth's developer type, taken from the profile's purpose.
    fn get_capacity_by_wealth(&self, wealth_type: BuildingOccupant_WealthType) -> i32 {
        let bt = LotInterface::get_building_type(self, true);
        if bt == 0 {
            return 0;
        }
        let bds = bds();
        let profile = bds.get_building_profile(bt.cast_unsigned());
        let dt = bds.get_developer_type(BuildingOccupant_PurposeType(profile.purpose), wealth_type);
        LotInterface::get_capacity_by_developer_type(self, dt, false)
    }

    /// Returns 0 unless asked for any state or the lot is in state 2 or 3. Otherwise returns the developer type's capacity from the first profile map that contains it.
    fn get_capacity_by_developer_type(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
        any_state: bool,
    ) -> i32 {
        if !any_state && self.state() & 0xfe != 2 {
            return 0;
        }
        let bt = LotInterface::get_building_type(self, true);
        if bt == 0 {
            return 0;
        }
        let profile = bds().get_building_profile(bt.cast_unsigned());
        for m in &profile.lookup_maps {
            if let Some(v) = map_find(m, developer_type.0) {
                return i32::from(v);
            }
        }
        0
    }

    /// Only computes a value in state 3, or in states 3 and 4 when asked. In the first profile map containing the developer type, returns its capacity minus the occupied share of the map's other types (population divided by capacity, summed in map order), rounded to nearest.
    fn get_available_capacity(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
        allow_state_4: bool,
    ) -> i32 {
        let st = self.state();
        if !allow_state_4 {
            if st != 3 {
                return 0;
            }
        } else if st.wrapping_sub(3) > 1 {
            return 0;
        }
        let bds = bds();
        let bt = LotInterface::get_building_type(self, true);
        let profile = bds.get_building_profile(bt.cast_unsigned());
        for (i, m) in profile.lookup_maps.iter().enumerate() {
            let Some(cap) = map_find(m, developer_type.0) else { continue };
            let mut free = 1.0f32;
            for (&k, &v) in m {
                if k != developer_type.0 {
                    let pops = self.populations();
                    if let Some(p) = map_find(&pops[i], k) {
                        free -= f32::from(p) / i32::from(v).to_f32_lossy();
                    }
                }
            }
            if free == 1.0f32 {
                return i32::from(cap);
            }
            // The profile's flag byte is not part of the interface record. It is read from the simulator's extension storage kept beside the profile map, and is 0 for a type without one.
            let flag28 = crate::building_development_simulator::BuildingDevelopmentSimulator::building_profile_ext(
                bt.cast_unsigned(),
            )
            .map_or(0, |e| e.flag_28)
                != 0;
            if !flag28 {
                return 0;
            }
            let r = free * i32::from(cap).to_f32_lossy() + ROUND_MAGIC;
            return i32::from(r.to_bits().trunc::<u16>());
        }
        0
    }

    /// Returns the developer type's population summed (as u16) over all population maps.
    fn get_population(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        let mut sum = 0u16;
        for m in self.populations().iter() {
            if let Some(v) = map_find(m, developer_type.0) {
                sum = sum.wrapping_add(v);
            }
        }
        i32::from(sum)
    }

    /// Returns a copy of the lot's population maps.
    fn get_populations(&self) -> Vec<BTreeMap<u32, u16>> {
        self.populations().clone()
    }
    /// Caps the value at the available capacity for the type (as u16). Stores it in the first map of the building type's profile that contains the type, then updates the primary occupant's wealth and returns true. Returns false when no map contains the type.
    fn set_population(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType, population: u16) -> bool {
        let avail = LotInterface::get_available_capacity(self, developer_type, false).trunc::<u16>();
        let value = if avail < population { avail } else { population };
        let bt = LotInterface::get_building_type(self, true);
        let profile = bds().get_building_profile(bt.cast_unsigned());
        self.ensure_population_slots(profile.lookup_maps.len());
        for (i, m) in profile.lookup_maps.iter().enumerate() {
            if map_find(m, developer_type.0).is_some() {
                self.populations_mut()[i].insert(developer_type.0, value);
                self.update_primary_occupant_wealth();
                return true;
            }
        }
        false
    }

    /// Returns the type's value from the travel population map, or 0 when absent.
    fn get_travel_population(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        map_find(&self.travel_populations(), developer_type.0).map_or(0, i32::from)
    }

    /// Clears the travel population map and the travel jobs, then updates jobs.
    fn reset_travel_population(&self) {
        self.travel_populations_mut().clear();
        self.travel_jobs.set([0.0; 3]);
        self.update_jobs();
    }

    /// Adds every population of the other lot into the travel map (as u16). Copies its job counts for wealth levels 1 to 3 into the travel job fields, then updates jobs.
    fn add_travel_population(&self, other_lot: Option<&Rc<dyn LotInterface>>) {
        let other = other_lot.expect("null cISC4Lot* (the original crashes)");
        let pops = other.get_populations();
        {
            let mut travel = self.travel_populations_mut();
            for m in &pops {
                for (&k, &v) in m {
                    let e = travel.entry(k).or_insert(0);
                    *e = v.wrapping_add(*e);
                }
            }
        }
        let mut jobs = [0.0f32; 4];
        other.get_jobs(&mut jobs);
        let t = self.travel_jobs.get();
        self.travel_jobs.set([jobs[1] + t[0], jobs[2] + t[1], jobs[3] + t[2]]);
        self.update_jobs();
    }

    /// Returns the stored travel-designated lot.
    fn get_travel_designate(&self) -> Option<Rc<dyn LotInterface>> {
        self.travel_designate.borrow().clone()
    }

    /// Sets the travel-designated lot. Does nothing if it is the same lot. Otherwise takes a reference on the new lot and releases the old one.
    fn set_travel_designate(&self, designated_lot: Option<&Rc<dyn LotInterface>>) {
        let same = match (&*self.travel_designate.borrow(), designated_lot) {
            (Some(o), Some(n)) => std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(n)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.travel_designate.borrow_mut(), designated_lot.cloned());
        drop(old);
    }

    /// Returns 0% without a building type or profile maps. Otherwise, for each map, takes the average capacity (integer division) times the summed population/capacity ratios, truncated to an integer per map. The total is divided by the sum of averages, giving 0 when that sum is not positive.
    fn get_occupancy(&self) -> f32 {
        let bt = LotInterface::get_building_type(self, true);
        if bt == 0 {
            return PERCENTAGE_ZERO;
        }
        let profile = bds().get_building_profile(bt.cast_unsigned());
        if profile.lookup_maps.is_empty() {
            return PERCENTAGE_ZERO;
        }
        self.ensure_population_slots(profile.lookup_maps.len());
        let mut acc = 0.0f32;
        let mut total = 0i32;
        for (i, m) in profile.lookup_maps.iter().enumerate() {
            let mut sum = 0.0f32;
            let mut caps = 0i32;
            let mut n = 0i32;
            for (&k, &v) in m {
                let p = *self.populations_mut()[i].entry(k).or_insert(0);
                let ratio = i32::from(p).to_f32_lossy() / i32::from(v).to_f32_lossy();
                sum += ratio;
                caps = caps.wrapping_add(i32::from(v));
                n += 1;
            }
            if n == 0 {
                continue;
            }
            let avg = caps / n;
            acc = ((acc + avg.to_f32_lossy() * sum).trunc_sat::<i32>()).to_f32_lossy();
            total = total.wrapping_add(avg);
        }
        if total <= 0 {
            return PERCENTAGE_ZERO;
        }
        acc / total.to_f32_lossy()
    }

    /// Clears the map. For each profile map, takes the average capacity (integer division). When the sum of averages is positive, each type gets its population/capacity ratio scaled by its map's average over that sum, accumulated across maps.
    fn get_occupancy_by_type(&self, out_occupancy: &mut BTreeMap<u32, Percentage>) {
        out_occupancy.clear();
        let bt = LotInterface::get_building_type(self, true);
        let profile = bds().get_building_profile(bt.cast_unsigned());
        if profile.lookup_maps.is_empty() {
            return;
        }
        self.ensure_population_slots(profile.lookup_maps.len());
        let mut avgs: Vec<i32> = Vec::new();
        let mut total = 0i32;
        for (i, m) in profile.lookup_maps.iter().enumerate() {
            avgs.push(0);
            let mut n = 0i32;
            for (&k, &v) in m {
                self.populations_mut()[i].entry(k).or_insert(0);
                avgs[i] = avgs[i].wrapping_add(i32::from(v));
                n += 1;
            }
            if n > 0 {
                avgs[i] /= n;
            }
            total = total.wrapping_add(avgs[i]);
        }
        if total > 0 {
            let tf = total.to_f32_lossy();
            for (i, m) in profile.lookup_maps.iter().enumerate() {
                for (&k, &v) in m {
                    let p = *self.populations_mut()[i].entry(k).or_insert(0);
                    let share =
                        i32::from(p).to_f32_lossy() / i32::from(v).to_f32_lossy() * (avgs[i].to_f32_lossy() / tf);
                    let e = out_occupancy.entry(k).or_insert(Percentage(0.0));
                    e.0 += share;
                }
            }
        }
    }

    /// Returns the travel jobs for wealth 1, 2 or 3, and 0 otherwise.
    fn get_travel_jobs(&self, wealth_type: BuildingOccupant_WealthType) -> f32 {
        let t = self.travel_jobs.get();
        match wealth_type.0 {
            1 => t[0],
            2 => t[1],
            3 => t[2],
            _ => 0.0,
        }
    }

    /// Zeroes entries 1 to 3. With a building type and a profile purpose, sets jobs per unit of demand from the demand simulator times the population of the lot's wealth developer type. Otherwise reads jobs from the building's properties: values keyed 0x2010, 0x2020 and 0x2030 go to entries 1, 2 and 3. Without a building, the lot configuration's method is called and its result is ignored.
    /// Returns 0 on the profile and property paths, where no value is computed for the return.
    fn get_jobs(&self, out_values: &mut [f32; 4]) -> f32 {
        out_values[1] = 0.0;
        out_values[2] = 0.0;
        out_values[3] = 0.0;
        let bt = LotInterface::get_building_type(self, true);
        if bt != 0 {
            let bds = bds();
            let profile = bds.get_building_profile(bt.cast_unsigned());
            if profile.purpose != 0 {
                let dt = bds.get_developer_type(
                    BuildingOccupant_PurposeType(profile.purpose),
                    BuildingOccupant_WealthType(u32::from(self.wealth())),
                );
                let pop = LotInterface::get_population(self, dt).trunc::<u16>();
                let ds = ctx().demand_sim();
                ds.calculate_jobs_per_unit_of_demand(out_values, dt.0.wrapping_add(1), 0);
                let p = i32::from(pop).to_f32_lossy();
                out_values[1] *= p;
                out_values[2] *= p;
                out_values[3] *= p;
                return out_values[3];
            }
        }
        let Some(building) = LotInterface::get_building(self) else {
            let lc = self.lot_configuration.borrow().clone();
            if let Some(lc) = lc {
                lc.get_id();
            }
            return 0.0;
        };
        let Some(holder) = building.as_occupant().as_property_holder() else { return 0.0 };
        let Some(keys) = holder.get_property(PROP_JOBS_KEYS) else { return 0.0 };
        let kv = keys.get_property_value_mut();
        let kp = kv.uint32_values();
        let count = kv.get_count();
        let fv = holder.get_property(PROP_JOBS_VALUES).map(|p| {
            let v = p.get_property_value_mut();
            v.get_count();
            v.float32_values()
        });
        let mut last = 0.0f32;
        let mut i = 0u32;
        while i < count {
            let key = kp.get(i as usize).copied().unwrap_or_default();
            let val = match &fv {
                // The float array is read at i/2 without checking its length: a short array reads as 0.
                Some(f) if !f.is_empty() => f.get((i / 2) as usize).copied().unwrap_or_default(),
                _ => {
                    // The odd element of the keys array is not checked either: it reads as 0 when missing.
                    u64::from(kp.get(i as usize + 1).copied().unwrap_or_default()).to_f32_lossy()
                }
            };
            match key {
                0x2010 => out_values[1] = val,
                0x2030 => out_values[3] = val,
                0x2020 => out_values[2] = val,
                _ => {}
            }
            last = val;
            i += 2;
        }
        last
    }

    /// Whether the lot needs power (flag bit 0x8).
    fn get_needs_power(&self) -> bool {
        self.flags() & 0x8 != 0
    }
    /// Whether the lot has power (flag bit 0x10).
    fn get_has_power(&self) -> bool {
        self.flags() & 0x10 != 0
    }
    /// Sets the has-power flag (bit 0x10).
    fn set_has_power(&self, has_power: bool) {
        let f = self.flags();
        self.put_flags(if has_power { f | 0x10 } else { f & !0x10 });
    }
    /// Whether the lot's vertices are locked (flag bit 0x40).
    fn get_vertices_are_locked(&self) -> bool {
        self.flags() & 0x40 != 0
    }
    /// Sets the vertices-locked flag (bit 0x40).
    fn set_vertices_are_locked(&self, vertices_are_locked: bool) {
        let f = self.flags();
        self.put_flags(if vertices_are_locked { f | 0x40 } else { f & !0x40 });
    }
}

// ---------------------------------------------------------------------------------------------
// LotImpl (R5-O0-05b: road access, traffic volume, serialization and the accessors)
// ---------------------------------------------------------------------------------------------

/// The version written when saving. Loading accepts versions up to this one.
pub const LOT_VERSION: u16 = 8;
/// The version written instead when a cell coordinate of the lot is above 255 (a lot in a giant city): the same
/// layout with 16-bit rect, location and size. Lots inside 256 cells never use it, so those saves stay byte-identical.
pub const LOT_VERSION_WIDE: u16 = 9;
/// Occupant type that identifies a building.
const BUILDING_OCCUPANT_TYPE: u32 = 0x2781_28a0;
/// `CalculateRoadAccess`: the building's occupant group of a ferry terminal (`movl $0x1304`).
const OCCUPANT_GROUP_FERRY_TERMINAL: u32 = 0x1304;
/// Occupant type of network edge queries used for road access.
const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;
/// The IID `CalculateRoadAccess` asks the occupants for: NetworkOccupantInterface (the av_iface's
/// `IID_ISC4_NETWORK_OCCUPANT` is the other value the same QI accepts).
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// The network types of `HasAnyNetworkFlag` / `FindNetworkOccupantOfType` (`movl $0x449`).
const ROAD_NETWORK_TYPES: u32 = 0x449;
/// The same set with DirtRoad (network type 11) added, used when the `nam` mod's DirtRoad access feature is on.
const ROAD_NETWORK_TYPES_WITH_DIRT_ROAD: u32 = ROAD_NETWORK_TYPES | (1 << 11);

// The rule defaults are these sets: the original's, and the original's with DirtRoad.
const _: () = assert!(
    ROAD_NETWORK_TYPES == framework::extension::rules::ORIGINAL_LOT_ROAD_ACCESS_NETWORKS
        && ROAD_NETWORK_TYPES_WITH_DIRT_ROAD == ROAD_NETWORK_TYPES | crate::extension::DIRT_ROAD_NETWORK_BIT
);

/// The network types that give a lot road access: the rule's set when a mod set one, else the original's set
/// ([`crate::extension::lot_road_access_networks`]).
pub fn road_access_network_types() -> u32 {
    crate::extension::with_rules(|rules| crate::extension::lot_road_access_networks(rules, false))
}

/// The networks a lot may face and those it faces only when nothing else is there: the rule's when a mod set them,
/// else the original's ([`crate::extension::lot_facing_networks`]).
pub fn lot_facing_networks() -> framework::extension::rules::LotFacingNetworks {
    crate::extension::with_rules(|rules| crate::extension::lot_facing_networks(rules, false))
}
/// Occupant type of prop queries used for ferry terminal road access.
const FERRY_PROP_OCCUPANT_TYPE: u32 = 0xa823_821e;
/// A ferry prop's type, with `0x1_0000` set, must equal this value.
const FERRY_PROP_TYPE: u32 = 0x2c53_0000;
/// Flag that a usable neighbouring network occupant must not have.
const FERRY_BLOCKING_NETWORK_FLAG: u32 = 0x20_0000;
/// X and Z offsets of the four neighbouring cells used for ferry terminal road access.
const FERRY_KDX: [i32; 4] = [-1, 0, 1, 0];
const FERRY_KDZ: [i32; 4] = [0, -1, 0, 1];
/// `UpdateTrafficVolume`'s residential travel populations by wealth 1..3 (`0x1010/0x1020/0x1030`).
const RES_TRAVEL_TYPES: [u32; 3] = [0x1010, 0x1020, 0x1030];
/// Its non-residential travel populations (`0x4100..0x4400`, summed).
const FREIGHT_TRAVEL_TYPES: [u32; 4] = [0x4100, 0x4200, 0x4300, 0x4400];

/// Most trips any one saved lot may declare; a corrupt count above it is rejected before any trip is read.
pub const MAX_SAVED_TRIPS: u32 = 1 << 24;

/// Writes one cell coordinate: 16 bits when `wide`, else one byte.
fn write_cell(s: &dyn OStream, v: u16, wide: bool) {
    if wide {
        s.set_uint16(v);
    } else {
        s.set_uint8(v.trunc::<u8>());
    }
}

/// Writes a rect of four cell coordinates to the stream (see [`write_cell`]).
pub fn write_rect(s: &dyn OStream, r: &[u16; 4], wide: bool) {
    for &c in r {
        write_cell(s, c, wide);
    }
}

/// Reads one byte, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a little-endian `u16`, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u16_checked(s: &dyn IStream) -> Result<u16, LoadError> {
    let mut v = 0u16;
    if s.get_uint16(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a little-endian `f32`, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_f32_checked(s: &dyn IStream) -> Result<f32, LoadError> {
    let mut v = 0f32;
    if s.get_float32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads one cell coordinate: 16 bits from version 9 on, else one byte.
fn read_cell_checked(s: &dyn IStream, version: u16) -> Result<u16, LoadError> {
    if version >= LOT_VERSION_WIDE { read_u16_checked(s) } else { read_u8_checked(s).map(u16::from) }
}

/// Reads a bool from one byte; any non-zero value is true.
fn read_bool_checked(s: &dyn IStream) -> Result<bool, LoadError> {
    read_u8_checked(s).map(|b| b != 0)
}

/// Reads two cell values: the low bytes of a 32-bit signed value for versions up to 5, single bytes up to version 8,
/// and 16-bit values from version 9.
fn read_cell_pair_checked(s: &dyn IStream, version: u16, mut cur: [u16; 2]) -> Result<[u16; 2], LoadError> {
    if version <= 5 {
        cur[0] = u16::from(read_i32_checked(s)?.trunc::<u8>());
        cur[1] = u16::from(read_i32_checked(s)?.trunc::<u8>());
    } else {
        cur[0] = read_cell_checked(s, version)?;
        cur[1] = read_cell_checked(s, version)?;
    }
    Ok(cur)
}

/// Reads one population map entry: a u32 key followed by a u16 value.
fn read_key_u16_checked(s: &dyn IStream) -> Result<(u32, u16), LoadError> {
    Ok((read_u32_checked(s)?, read_u16_checked(s)?))
}

impl LotImpl {
    /// Deserializes the lot, reporting why a record was refused. The version history and field order are those of
    /// [`Serializable::read`]: an unknown version, a trip count above [`MAX_SAVED_TRIPS`] and a truncated record
    /// are typed errors, and every scalar read is stored back into the state.
    pub fn read_checked(&self, istream: &dyn IStream) -> Result<(), LoadError> {
        self.put_initialized(1);
        let version = read_u16_checked(istream)?;
        if version > LOT_VERSION_WIDE {
            return Err(LoadError::UnsupportedVersion {
                expected: u32::from(LOT_VERSION_WIDE),
                got: u32::from(version),
            });
        }
        self.put_lot_configuration_id(read_u32_checked(istream)?);
        self.put_flags(read_u8_checked(istream)?);
        let mut r = self.rect();
        if version <= 5 {
            let mut v = [0i32; 4];
            for x in &mut v {
                *x = read_i32_checked(istream)?;
            }
            r = [
                v[0].trunc::<u16>() & 0xff,
                v[1].trunc::<u16>() & 0xff,
                v[2].trunc::<u16>() & 0xff,
                v[3].trunc::<u16>() & 0xff,
            ];
        } else {
            for x in &mut r {
                *x = read_cell_checked(istream, version)?;
            }
        }
        self.put_rect(r);
        self.put_location(read_cell_pair_checked(istream, version, self.location())?);
        self.put_altitude(read_f32_checked(istream)?);
        self.put_slope_at_construction(read_f32_checked(istream)?);
        self.put_slope(read_f32_checked(istream)?);
        self.put_size(read_cell_pair_checked(istream, version, self.size())?);
        self.put_facing(read_u8_checked(istream)?);
        self.put_state(read_u8_checked(istream)?);
        self.put_condition(read_u8_checked(istream)?);
        self.put_zone_type(read_u8_checked(istream)?);
        self.put_wealth(read_u8_checked(istream)?);
        if version <= 5 {
            let b = read_bool_checked(istream)?;
            LotInterface::set_vertices_are_locked(self, b);
        }
        self.put_state_change_day(read_u32_checked(istream)?);
        self.put_building_type(read_u32_checked(istream)?);
        if version <= 5 {
            let b = read_bool_checked(istream)?;
            let f = self.flags();
            self.put_flags(if b { f | 8 } else { f & 0xf7 });
            let b = read_bool_checked(istream)?;
            LotInterface::set_has_power(self, b);
            let b = read_bool_checked(istream)?;
            LotInterface::set_historical(self, b);
        }
        self.put_vacate_reason(read_u8_checked(istream)?);
        let s = istream;
        let unit: Option<Rc<dyn BusinessUnitInterface>> =
            ::av_lib::load_save::read_serializable::<dyn BusinessUnitInterface>(s, false).ok().flatten();
        *self.unit.borrow_mut() = unit;
        drop(self.travel_designate.borrow_mut().take());
        let td: Option<Rc<dyn LotInterface>> =
            ::av_lib::load_save::read_serializable::<dyn LotInterface>(s, false).ok().flatten();
        *self.travel_designate.borrow_mut() = td;
        let n = read_u8_checked(istream)?;
        self.populations_mut().resize(n as usize, BTreeMap::new());
        for i in 0..n as usize {
            let count = read_u8_checked(istream)?;
            for _ in 0..count {
                let (k, v) = read_key_u16_checked(istream)?;
                if let Some(slot) = self.populations_mut().get_mut(i) {
                    slot.insert(k, v);
                }
            }
        }
        let count = read_u8_checked(istream)?;
        for _ in 0..count {
            let (k, v) = read_key_u16_checked(istream)?;
            self.travel_populations_mut().insert(k, v);
        }
        let mut tj = self.travel_jobs.get();
        for x in &mut tj {
            *x = read_f32_checked(istream)?;
        }
        self.travel_jobs.set(tj);
        self.holder.read(istream);
        if version >= 7 {
            let trips = read_bounded_count(istream, MAX_SAVED_TRIPS)?;
            for _ in 0..trips {
                let mut t = TripData::default();
                if !t.read(istream) {
                    return Err(LoadError::StreamError);
                }
                self.trip_data.borrow_mut().push(Rc::new(t));
            }
            if version >= 8 {
                self.put_traffic_random(read_u8_checked(istream)?);
            }
        }
        if istream.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl LotImpl {
    /// Returns true unless a ferry prop on the lot's rect is found. If one is, returns false, unless a neighbouring cell around that prop has a traffic network occupant of type 0x449 without flag 0x200000, in which case returns true. The last ferry prop found decides. The occupant references are released.
    pub fn calculate_ferry_terminal_road_access(&self) -> bool {
        let [x1, z1, x2, z2] = self.rect();
        let om = ctx().occupant_manager();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&[i32::from(x1), i32::from(z1)]),
            Some(&[i32::from(x2), i32::from(z2)]),
            FERRY_PROP_OCCUPANT_TYPE,
            u32::MAX,
        );
        let mut access = true;
        for occ in &list {
            let Some(prop) = occ.as_prop_occupant() else {
                continue;
            };
            if prop.get_prop_type() | 0x1_0000 != FERRY_PROP_TYPE {
                continue;
            }
            let mut pos = [0f32; 3];
            occ.get_position(&mut pos);
            let city = ctx().city();
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            let map = ctx().traffic_network_map();
            access = false;
            for i in 0..4 {
                let n = map.find_network_occupant_of_type(
                    cx.wrapping_add(FERRY_KDX[i]),
                    cz.wrapping_add(FERRY_KDZ[i]),
                    road_access_network_types(),
                    true,
                );
                if let Some(n) = n
                    && !n.has_network_flag(FERRY_BLOCKING_NETWORK_FLAG)
                {
                    access = true;
                }
            }
        }
        access
    }

    /// Buildings in the ferry terminal group use the ferry check. Otherwise, for the facing direction (zones 1 to 6) or edges 0 to 3, looks at the neighbouring cells at that lot edge for network occupants of type 0xc772bf98. The first one with network flag 0x449 sets the cached road-access flag to true and returns true. If none is found, the cached flag is set to false.
    pub fn calculate_road_access(&self) -> bool {
        if let Some(b) = LotInterface::get_building(self)
            && b.as_occupant().is_occupant_group(OCCUPANT_GROUP_FERRY_TERMINAL)
        {
            return self.calculate_ferry_terminal_road_access();
        }
        let lm = ctx().lot_manager();
        let om = ctx().occupant_manager();
        let (mut edge, last) = if self.zone_type().wrapping_sub(1) <= 5 {
            let f = i32::from(self.facing());
            (f, f)
        } else {
            (0, 3)
        };
        loop {
            let [x1, z1, x2, z2] = self.rect();
            let rect = GridRect::<i32> { x1: i32::from(x1), y1: i32::from(z1), x2: i32::from(x2), y2: i32::from(z2) };
            let mut cells = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
            lm.get_neighbor_cells_at_edge_of_lot(&rect, 1i32.wrapping_shl(edge.cast_unsigned()), &mut cells);
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            om.get_occupants_by_standard_city_cells(
                &mut list,
                Some(&[cells.x1, cells.y1]),
                Some(&[cells.x2, cells.y2]),
                NETWORK_OCCUPANT_TYPE,
                u32::MAX,
            );
            let occupants = list.clone();
            for occ in &occupants {
                let Some(net) = occ.as_network_occupant() else { continue };
                if net.has_any_network_flag(road_access_network_types()) {
                    self.road_access.borrow_mut().insert(0, true);
                    om.release_occupant_list(&mut list);
                    return true;
                }
            }
            om.release_occupant_list(&mut list);
            let more = edge < last;
            edge += 1;
            if !more {
                break;
            }
        }
        self.road_access.borrow_mut().insert(0, false);
        false
    }

    /// Returns road access for the purpose. If the lot has road access, caches true for the purpose. Otherwise caches false and checks the neighbouring lots in directions 1, 2, 4 and 8 until one answers. A neighbour in state 2 to 4 whose building's profile purpose matches gives its organic road access. The answer is cached and returned.
    pub fn calculate_organic_road_access(&self, purpose_type: BuildingOccupant_PurposeType) -> bool {
        let has = LotInterface::has_road_access(self);
        self.road_access.borrow_mut().entry(purpose_type.0).or_insert(false);
        if has {
            self.road_access.borrow_mut().insert(purpose_type.0, true);
            return true;
        }
        self.road_access.borrow_mut().insert(purpose_type.0, false);
        let lm = ctx().lot_manager();
        let bds = bds();
        let me: Rc<dyn LotInterface> = self.rc();
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        for dir in [1, 2, 4, 8] {
            lm.get_lots_surrounding_lot(Some(&me), &mut lots, dir);
        }
        let mut found = false;
        for lot in &lots {
            if found {
                continue;
            }
            if lot.get_state().0.wrapping_sub(2) <= 2 {
                let bt = lot.get_building_type(true);
                let purpose = bds.get_building_profile(bt.cast_unsigned()).purpose;
                if purpose == purpose_type.0 {
                    found = lot.has_organic_road_access(BuildingOccupant_PurposeType(purpose));
                }
            }
        }
        self.road_access.borrow_mut().insert(purpose_type.0, found);
        found
    }

    /// Unless the first trip has bit 1 set, clears the trips and pushes one trip with count 1, the given type, index 0, flags 2, and the remaining fields zero.
    fn reset_trips(&self, ty: u8) {
        let mut l = self.trip_data.borrow_mut();
        if !l.is_empty() && l[0].byte_36 & 2 != 0 {
            return;
        }
        l.clear();
        l.insert(
            0,
            Rc::new(TripData {
                value_30: 1,
                byte_34: ty,
                byte_35: 0,
                byte_36: 2,
                byte_37: 0,
                float_3c: 0.0,
                ..Default::default()
            }),
        );
    }

    /// Zones 7..=9 (type 3) need road access and no travel designation. When livable, the sum of their freight travel populations (u16 each), times the traffic simulator's freight scaling factor and rounded up (`0.5 + v + 1.5*2^23`, minus one when v equals it), is the volume for index 2.
    /// Zones 1..=3: when livable, the first nonzero travel population for the wealth level (1..3, type 0..2) times the residential simulator's workforce percentage for this cell, rounded down (`-0.5 + v + 1.5*2^23`, plus one when v equals it), with a minimum of 1.
    /// The traffic simulator's travel strategy percentages for that wealth (three entries) split the count: up to 49 (`& 0xfffe`), the whole count goes to the first index whose running u8 sum `1 + round(p*100)` passes 0xf0; above that, each index gets the low 16 bits of `p * count + 1.5*2^23`.
    /// Other zones get nothing. If not livable, there is no population, or the count is zero (u16), the trips are reset via [`Self::reset_trips`].
    /// With a count: trips flagged in bit 1 of the flags are erased; for each index 0..=2, trips of other types are erased and the counts for that index are summed. If short, the deficit (u16) goes to the first trip of that index whose state is 4..=5, otherwise a new trip is pushed (state set to 4 when the index already had a trip). If over, trips of that index in state 4 absorb the excess (erased while it covers them), then any trip of the index.
    /// Trips created here leave their remaining fields zeroed.
    pub fn update_traffic_volume_impl(&self) {
        let (mut x, mut z) = (0i32, 0i32);
        LotInterface::get_location(self, &mut x, &mut z);
        let zone = LotInterface::get_zone_type(self).cast_unsigned();
        let mut vol = [0u16; 3];
        let ty: u8;
        let count: u32;
        if zone.wrapping_sub(7) < 3 {
            if !LotInterface::has_road_access(self) {
                return;
            }
            if LotInterface::get_travel_designate(self).is_some() {
                return;
            }
            if !LotInterface::is_in_livable_state(self) {
                return self.reset_trips(3);
            }
            let ts = ctx().traffic_sim();
            let factor = ts.get_freight_scaling_factor();
            let mut sum = 0i32;
            for t in FREIGHT_TRAVEL_TYPES {
                let p = LotInterface::get_travel_population(self, BuildingDevelopmentSimulator_DeveloperType(t))
                    .trunc::<u16>();
                sum = i32::from(p).wrapping_add(sum);
            }
            let v = sum.to_f32_lossy() * factor;
            let bits = (0.5f32 + v + ROUND_MAGIC).to_bits().cast_signed();
            let lo = bits.wrapping_sub(ROUND_MAGIC_BITS);
            let below = bits.wrapping_sub(ROUND_MAGIC_BITS + 1);
            let n = if v == below.to_f32_lossy() { below } else { lo };
            vol[2] = n.trunc::<u16>();
            ty = 3;
            count = n.cast_unsigned();
        } else if zone.wrapping_sub(1) <= 2 {
            if !LotInterface::is_in_livable_state(self) {
                return self.reset_trips(0);
            }
            let rs = ctx().residential_sim();
            let pct = rs.get_cell_workforce_percent(x.cast_unsigned(), z.cast_unsigned());
            let mut found = None;
            for (i, t) in RES_TRAVEL_TYPES.iter().enumerate() {
                let p = LotInterface::get_travel_population(self, BuildingDevelopmentSimulator_DeveloperType(*t))
                    .trunc::<u16>();
                if p != 0 {
                    found = Some((p, i.trunc::<u32>() + 1, i.trunc::<u8>()));
                    break;
                }
            }
            let Some((pop, wealth, t)) = found else { return self.reset_trips(0) };
            let v = pct * i32::from(pop).to_f32_lossy();
            let bits = (-0.5f32 + v + ROUND_MAGIC).to_bits().cast_signed();
            let lo = bits.wrapping_sub(ROUND_MAGIC_BITS);
            let above = bits.wrapping_sub(ROUND_MAGIC_BITS - 1);
            let mut n = if v == above.to_f32_lossy() { above } else { lo };
            if n == 0 {
                n = 1;
            }
            let mut pcts = vec![Percentage(0.0); 3];
            let ts = ctx().traffic_sim();
            ts.get_travel_strategy_percentages(BuildingOccupant_WealthType(wealth), &mut pcts);
            if (n.cast_unsigned() & 0xfffe) <= 49 {
                let r = u32::from(self.traffic_random());
                let mut acc = 1u8;
                for i in 0..3 {
                    let b = (pcts[i].0 * 100.0f32 + ROUND_MAGIC).to_bits().cast_signed();
                    acc = i32::from(acc).wrapping_add(b).wrapping_sub(ROUND_MAGIC_BITS).trunc::<u8>();
                    if u32::from(acc) > r {
                        vol[i] = n.trunc::<u16>();
                        break;
                    }
                }
            } else {
                let f = f32::from(n.trunc::<u16>());
                for i in 0..3 {
                    vol[i] = (pcts[i].0 * f + ROUND_MAGIC).to_bits().trunc::<u16>();
                }
            }
            ty = t;
            count = n.cast_unsigned();
        } else {
            return;
        }
        if count.trunc::<u16>() == 0 {
            return self.reset_trips(ty);
        }
        let mut l = self.trip_data.borrow_mut();
        l.retain(|t| t.byte_36 & 2 == 0);
        for idx in 0..3u8 {
            let want = u32::from(vol[idx as usize]);
            let mut sum = 0u32;
            l.retain(|t| {
                if t.byte_34 != ty {
                    return false;
                }
                if t.byte_35 == idx {
                    sum = sum.wrapping_add(t.value_30);
                }
                true
            });
            if sum < want {
                let mut deficit = want.wrapping_sub(sum).trunc::<u16>();
                let mut had = false;
                if deficit != 0 {
                    for t in l.iter_mut() {
                        if t.byte_35 == idx {
                            had = true;
                            if t.byte_37 & 0xfe == 4 {
                                let t = Rc::make_mut(t);
                                t.value_30 = t.value_30.wrapping_add(u32::from(deficit));
                                deficit = 0;
                            }
                        }
                        if deficit == 0 {
                            break;
                        }
                    }
                }
                if deficit != 0 {
                    let f37 = (u8::from(had) << 2) & 4;
                    l.push(Rc::new(TripData {
                        value_30: u32::from(deficit),
                        byte_34: ty,
                        byte_35: idx,
                        byte_36: 0,
                        byte_37: f37,
                        float_3c: 0.0,
                        ..Default::default()
                    }));
                }
            } else if sum > want {
                let mut excess = sum.wrapping_sub(want).trunc::<u16>();
                let mut i = 0;
                while excess != 0 && i < l.len() {
                    if l[i].byte_35 == idx && l[i].byte_37 == 4 {
                        let c = l[i].value_30;
                        if u32::from(excess) < c {
                            Rc::make_mut(&mut l[i]).value_30 = c - u32::from(excess);
                            excess = 0;
                            break;
                        }
                        excess = (u32::from(excess) - c).trunc::<u16>();
                        l.remove(i);
                    } else {
                        i += 1;
                    }
                }
                let mut i = 0;
                while excess != 0 && i < l.len() {
                    if l[i].byte_35 == idx {
                        let c = l[i].value_30;
                        if c <= u32::from(excess) {
                            excess = (u32::from(excess) - c).trunc::<u16>();
                            l.remove(i);
                            continue;
                        }
                        Rc::make_mut(&mut l[i]).value_30 = c - u32::from(excess);
                        break;
                    }
                    i += 1;
                }
            }
        }
    }
}

impl TrafficSource for LotImpl {
    /// Returns the shared trip-data list stored on this lot.
    fn get_trip_data_list(&self) -> Rc<RefCell<Vec<Rc<TripData>>>> {
        self.trip_data.clone()
    }

    /// Recomputes this lot's traffic volume.
    fn update_traffic_volume(&self) {
        self.update_traffic_volume_impl();
    }

    /// Returns the source-cell rectangle, read from four stored i32 fields: the first two packed as one 64-bit value and the last two as another.
    fn get_source_cells(&self) -> GridRect<i32> {
        let [x1, z1, x2, z2] = self.rect();
        GridRect { x1: i32::from(x1), y1: i32::from(z1), x2: i32::from(x2), y2: i32::from(z2) }
    }
}

#[cfg(test)]
mod tests_reset_trips;
#[cfg(test)]
mod tests_update_jobs;
#[cfg(test)]
mod tests_update_jobs_shipped_buildings;

#[cfg(test)]
mod tests_init_config;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_state;
#[cfg(test)]
mod tests_wide_cells;

/// Shifts one 16-bit cell coordinate by a whole number of cells, staying inside the `u16` range.
fn shift_cell(v: u16, d: i32) -> u16 {
    u16::try_from((i32::from(v) + d).clamp(0, i32::from(u16::MAX))).unwrap_or(u16::MAX)
}

/// Moves the rectangle and the location by `(dx_cells, dz_cells)`; the size, the facing and the state stay. The trip
/// data and the travel designate are tied to the old roads, so they are cleared and the traffic simulator rebuilds them.
impl av_iface::world_translate::WorldTranslate for LotImpl {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let [x1, z1, x2, z2] = self.rect();
        self.put_rect([
            shift_cell(x1, dx_cells),
            shift_cell(z1, dz_cells),
            shift_cell(x2, dx_cells),
            shift_cell(z2, dz_cells),
        ]);
        let [lx, lz] = self.location();
        self.put_location([shift_cell(lx, dx_cells), shift_cell(lz, dz_cells)]);
        self.trip_data.borrow_mut().clear();
        *self.travel_designate.borrow_mut() = None;
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn lot_lands_at_300_with_exact_coordinates() {
        let lot = LotImpl::new_default();
        lot.put_rect([44, 45, 47, 48]);
        lot.put_location([47, 45]);
        lot.put_size([4, 4]);
        lot.put_facing(1);
        lot.trip_data.borrow_mut().push(Rc::new(TripData::default()));
        let other: Rc<dyn LotInterface> = LotImpl::new_default();
        *lot.travel_designate.borrow_mut() = Some(other);

        lot.translate_world(256, 256);

        assert_eq!(lot.rect(), [300, 301, 303, 304]);
        assert_eq!(lot.location(), [303, 301]);
        assert_eq!(lot.size(), [4, 4]);
        assert_eq!(lot.facing(), 1);
        assert!(lot.trip_data.borrow().is_empty());
        assert!(lot.travel_designate.borrow().is_none());
        let (mut x, mut z) = (0, 0);
        lot.get_location(&mut x, &mut z);
        assert_eq!((x, z), (303, 301));
    }

    #[test]
    fn shift_never_leaves_the_u16_range() {
        let lot = LotImpl::new_default();
        lot.put_rect([2, 2, 5, 5]);
        lot.translate_world(-10, 1);
        assert_eq!(lot.rect(), [0, 3, 0, 6]);
    }
}
