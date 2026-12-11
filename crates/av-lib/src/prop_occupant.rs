use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use framework::date::{JulianDate, SharedDate};
use framework::random::RandomSuper;

/// Resource type ID of prop placement properties; `create_instance` accepts `0xa83479d3`.
pub const TYPE_ID_PROP_PLACEMENT_PROPERTIES: u32 = 0xa83479d3;

/// The prop placement properties. The persist resource base comes first, then the serialized
/// fields, as read and written by the serial read and write functions.
#[derive(Clone, Debug, PartialEq)]
pub struct PropPlacementProperties {
    pub byte_1c: u8,
    pub byte_1d: u8,
    /// Four bytes.
    pub bytes_1e: [u8; 4],
    /// Four 3-float vectors (`CreateInstance` fills them with zero).
    pub vectors: [[f32; 3]; 4],
    /// Four floats.
    pub floats_54: [f32; 4],
    /// 80 bytes read and written as one raw field.
    pub raw_bytes: [u8; 80],
}

impl PropPlacementProperties {
    /// The object `CreateInstance` builds: the `vectors` are set to zero (0.0); the original leaves
    /// the other fields as the allocator gave them (not zeroed). Here they are 0.
    pub fn new() -> Self {
        Self {
            byte_1c: 0,
            byte_1d: 0,
            bytes_1e: [0; 4],
            vectors: [[0.0; 3]; 4],
            floats_54: [0.0; 4],
            raw_bytes: [0; 80],
        }
    }
}

impl Default for PropPlacementProperties {
    fn default() -> Self {
        Self::new()
    }
}

/// The PersistDBSerialRecord fields SerialRead/SerialWrite use. The interface is not in
/// av_iface yet: this seam carries only the six methods, with the original's argument shapes
/// (`GetFieldUint8(unsigned char&)`, `GetFieldVoid(void*, unsigned)`, ...).
pub trait SerialRecordFields {
    fn get_field_uint8(&mut self, v: &mut u8) -> bool;
    fn get_field_float32(&mut self, v: &mut f32) -> bool;
    fn get_field_void(&mut self, v: &mut [u8]) -> bool;
    fn set_field_uint8(&mut self, v: u8) -> bool;
    fn set_field_float32(&mut self, v: f32) -> bool;
    fn set_field_void(&mut self, v: &[u8]) -> bool;
}

/// The factory's destructor is this type's `Drop`. The factory is a persist resource factory with a reference count and a critical section.
#[derive(Default)]
pub struct PropPlacementPropertiesFactory;

impl PropPlacementPropertiesFactory {
    /// Only type `0xa83479d3` builds a value: a 192-byte persist resource with empty vectors. The IID check that follows in the caller is not done here, because the persist resource's the interface lookup is not ported yet. Any other type yields `None`.
    pub fn create_instance(&self, type_id: u32) -> Option<PropPlacementProperties> {
        if type_id == TYPE_ID_PROP_PLACEMENT_PROPERTIES {
            return Some(PropPlacementProperties::new());
        }
        None
    }

    /// Reads, in order: two bytes, four bytes, four groups of three floats, four floats, and an 80-byte block. The values read are ignored; always returns true.
    pub fn serial_read(&self, res: &mut PropPlacementProperties, rec: &mut dyn SerialRecordFields) -> bool {
        rec.get_field_uint8(&mut res.byte_1c);
        rec.get_field_uint8(&mut res.byte_1d);
        for b in &mut res.bytes_1e {
            rec.get_field_uint8(b);
        }
        for v in &mut res.vectors {
            rec.get_field_float32(&mut v[0]);
            rec.get_field_float32(&mut v[1]);
            rec.get_field_float32(&mut v[2]);
        }
        for f in &mut res.floats_54 {
            rec.get_field_float32(f);
        }
        rec.get_field_void(&mut res.raw_bytes);
        true
    }

    /// Writes the same fields in the same order as `serial_read`; always returns true.
    pub fn serial_write(&self, res: &PropPlacementProperties, rec: &mut dyn SerialRecordFields) -> bool {
        rec.set_field_uint8(res.byte_1c);
        rec.set_field_uint8(res.byte_1d);
        for &b in &res.bytes_1e {
            rec.set_field_uint8(b);
        }
        for v in &res.vectors {
            rec.set_field_float32(v[0]);
            rec.set_field_float32(v[1]);
            rec.set_field_float32(v[2]);
        }
        for &f in &res.floats_54 {
            rec.set_field_float32(f);
        }
        rec.set_field_void(&res.raw_bytes);
        true
    }
}

/// `struct tm` fields the initializer reads after `localtime(time(NULL))`.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTime {
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
}

/// Module statics. Shared constants such as `k_zero`, `k_one`, colour values and the percentage bounds come from the av_iface and av_scene3d crates and are not repeated here.
pub struct PropOccupantStatics {
    /// sTypeList: `std::vector<unsigned int>(1, 0)`.
    pub type_list: Vec<u32>,
    /// The shared random generator for prop occupants.
    pub random: RandomSuper,
    /// sPropOccupantAllocator = 0xa0.
    pub prop_occupant_allocator: u32,
    /// sPropOccupantTerrainDecalAllocator = 0xe0.
    pub terrain_decal_allocator: u32,
    /// sPropOccupantVisualEffectAllocator = 0xe8.
    pub visual_effect_allocator: u32,
    /// sPropOccupantBurntBuildingAllocator = 0x128.
    pub burnt_building_allocator: u32,
    /// sPropOccupantAutomataControllerAllocator = 0xe0.
    pub automata_controller_allocator: u32,
}

/// Seed for the random generator, computed from the local time. A valid date gives the seconds since the reference date (day count times 86400, plus the time of day) `XORed` with `0xac09c2ec`, as a 32-bit value. An invalid date (day number 0) gives `0xac09c2ec`.
pub fn prop_occupant_random_seed(tm: &LocalTime, ref_jday: u32) -> u32 {
    let jday =
        JulianDate::to_jday((tm.mon + 1).cast_unsigned(), tm.mday.cast_unsigned(), (tm.year + 1900).cast_unsigned());
    if jday == 0 {
        return 0xac09c2ec;
    }
    let days = jday.wrapping_sub(ref_jday).wrapping_mul(86400);
    let secs = (tm.min.cast_unsigned())
        .wrapping_mul(60)
        .wrapping_add(tm.sec.cast_unsigned())
        .wrapping_add((tm.hour.cast_unsigned()).wrapping_mul(3600))
        .wrapping_add(days);
    secs ^ 0xac09c2ec
}

/// Initializes the statics: the type list, the allocation sizes, and the random generator, seeded from the local time. This is the only place the generator is seeded. The caller supplies the local time and the reference date's day number.
pub fn init_prop_occupant_statics(tm: &LocalTime, ref_jday: u32) -> PropOccupantStatics {
    let type_list = vec![0u32; 1];
    let prop_occupant_allocator = 0xa0;
    let random = RandomSuper::new(prop_occupant_random_seed(tm, ref_jday));
    PropOccupantStatics {
        type_list,
        random,
        prop_occupant_allocator,
        terrain_decal_allocator: 0xe0,
        visual_effect_allocator: 0xe8,
        burnt_building_allocator: 0x128,
        automata_controller_allocator: 0xe0,
    }
}

// ---------------------------------------------------------------------------------------------
// PropOccupant (sheet R7-O0-18)
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use crate::load_save_help::{LoadError, read_s3d_vector3, read_u32_checked, write_s3d_vector3};
use crate::occupant::Occupant;
use av_iface::{
    DateInterface, EngineString, ModelInstanceInterface, Object, OccupantInterface, PlaceableObject3DInterface,
    PropOccupantPropTimerMask, TwentyFourHourClockInterface,
};
use av_iface::{IStream, OStream, Serializable, Vector3};
use framework::message2::{Message2, MessageRef, MessageServer2Interface};

/// Class ID of prop occupants.
pub const CLSID_PROP_OCCUPANT: u32 = 0x2977aa47;
/// The message `DoMessage` handles: the animation tick.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// The message posted by `set_state` when the prop state changes.
pub const MSG_PROP_STATE_CHANGED: u32 = <msg::PropStateChanged as MessageId>::ID;
/// The property `set_state` checks with `has_property` before it sets the model frames.
pub const PROP_STATE_ANIMATED: u32 = 0x4a70d491;
/// Salt `XORed` into the random seed; see [`prop_occupant_random_seed`].
pub const PROP_OCCUPANT_RANDOM_SALT: u32 = 0xac09_c2ec;

/// Allocation size of a prop occupant: 0xa0 bytes. In this port an `Rc` does the allocating and freeing.
pub const PROP_OCCUPANT_ALLOC_SIZE: usize = 0xa0;

/// The type list starts with one entry, 0.
#[cfg(not(test))]
static TYPE_LIST: LazyLock<Mutex<Vec<u32>>> = LazyLock::new(|| Mutex::new(vec![0u32; 1]));

/// Under test every thread has its own list, so tests that reset and fill it do not disturb each other
/// when they run in parallel.
#[cfg(test)]
mod test_type_list {
    use std::sync::Mutex;

    thread_local! {
        static LIST: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(vec![0u32; 1])));
    }

    pub(super) fn get() -> &'static Mutex<Vec<u32>> {
        LIST.with(|l| *l)
    }
}

/// The type list: the process-wide one, or this thread's in a test build.
fn type_list_cell() -> &'static Mutex<Vec<u32>> {
    #[cfg(not(test))]
    {
        &TYPE_LIST
    }
    #[cfg(test)]
    {
        test_type_list::get()
    }
}

/// The shared random generator. It is seeded on first use (or via [`set_s_random`]), not at program load; the seed is the wall clock, counted as a program-start generator's ([`static_seed_at`]).
static RANDOM: LazyLock<Mutex<RandomSuper>> = LazyLock::new(|| {
    let seed = static_seed_at(crate::lot_base_texture_occupant::local_now());
    Mutex::new(RandomSuper::new(seed).game_static())
});

/// Seed of the file's program-start generator at the local time `now`: seconds counted from Julian day 0, `XORed` with [`PROP_OCCUPANT_RANDOM_SALT`].
fn static_seed_at(now: framework::class_registry::LocalTime) -> u32 {
    crate::lot_base_texture_occupant::static_random_seed(now, PROP_OCCUPANT_RANDOM_SALT)
}

/// Reseeds the shared random generator; used by tests and by initialization.
pub fn set_s_random(seed: u32) {
    *RANDOM.lock().unwrap() = RandomSuper::new(seed).game_static();
}

/// Resets sTypeList to its initial `{0}` (tests).
pub fn reset_type_list() {
    *type_list_cell().lock().unwrap() = vec![0u32; 1];
}

/// A copy of sTypeList (tests).
pub fn type_list() -> Vec<u32> {
    type_list_cell().lock().unwrap().clone()
}

/// Returns the index of type `t` in the type list. A type not yet present is appended and gets the previous length. The index is returned as a 16-bit value.
pub fn get_prop_type_index(t: u32) -> u16 {
    let mut list = type_list_cell().lock().unwrap();
    let size = list.len();
    let i = list.iter().position(|&x| x == t).unwrap_or(size);
    if i == size {
        list.push(t);
    }
    i.trunc::<u16>()
}

use framework::x86::cvttss2si;

/// `SL::spMS2`: the message server service.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Fetches the 24-hour clock service without a null check; it is dereferenced straight away.
fn sp_24_hour_clock() -> Rc<dyn TwentyFourHourClockInterface> {
    ctx().clock_24_hour()
}

/// A 72-byte block holding a date range; allocated when a date range is set.
pub struct PropDateRange {
    /// Days between two starts (365: same month/day next year); 0 disables `TickSimulatorDate`.
    pub period: u32,
    /// Days the condition stays on (never 0).
    pub duration: u32,
    /// Start of the next window.
    pub start: SharedDate,
    /// End of the window (`start + duration`).
    pub end: SharedDate,
}

impl PropDateRange {
    /// Creates a date range whose two dates are at julian day 0. The caller sets the period and duration right afterwards.
    pub fn new() -> Self {
        Self { period: 0, duration: 0, start: SharedDate::new(0), end: SharedDate::new(0) }
    }
}

impl Default for PropDateRange {
    fn default() -> Self {
        Self::new()
    }
}

/// The calls the prop occupant makes through its own virtual methods. They are virtual (the
/// prop occupant subclasses override some) and the occupant base and the exemplar property
/// holder base are other fichas', so the most-derived object answers them. The base keeps no
/// pointer to it: the methods that make these calls take it as `this`.
pub trait PropOccupantVirtuals {
    /// Whether the occupant has been initialized.
    fn is_initialized(&self) -> bool;
    /// The placeable 3D object of this occupant, if it has one.
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
    /// Whether the exemplar property holder has the property with the given ID.
    fn has_property(&self, id: u32) -> bool;
    /// The object as its occupant subobject.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    /// This object viewed as the prop occupant interface, as carried by the message `set_state` sends.
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>>;
    fn set_state(&self, state: u32);
    /// Reports the prop timer state for the given mask.
    fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool;
    fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool);
}

/// Occupant type ID that props are constructed with.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;
/// Interface ID that `query_interface` answers with the message target 2 interface.
pub const IID_PROP_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Second interface ID that `query_interface` answers with this object.
pub const IID_PROP_OCCUPANT_E9793A65: u32 = 0xe979_3a65;

fn vec3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

/// The date range of a saved prop, as the record stores it (dates as Julian day numbers).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PropDateRecord {
    /// Days between two starts.
    pub period: u32,
    /// Days the condition stays on.
    pub duration: u32,
    /// Julian day number of the start.
    pub start_day: u32,
    /// Julian day number of the end.
    pub end_day: u32,
}

/// The plain-data (`Send + Sync`) contents of a saved prop occupant record after the base occupant: what
/// [`PropOccupant::read_checked`] decodes before storing it into the occupant's cells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PropRecord {
    /// The prop type tag (the entry of the type list, not the index).
    pub type_tag: u32,
    /// Bounding box minimum.
    pub bbox_min: [f32; 3],
    /// Bounding box maximum.
    pub bbox_max: [f32; 3],
    /// Orientation (stored as a signed byte).
    pub orientation: u8,
    /// State.
    pub state: u8,
    /// Start of the time of day range.
    pub time_start: u8,
    /// End of the time of day range.
    pub time_end: u8,
    /// The simulator date range, when the record has one.
    pub date: Option<PropDateRecord>,
    /// Random chance, percent.
    pub random_chance: u8,
    /// Prop usage.
    pub usage: u8,
    /// Lot tag (-1: none).
    pub lot_tag: i32,
    /// Timer bits.
    pub timer_bits: u8,
}

fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

fn read_vec3_checked(s: &dyn IStream) -> Result<[f32; 3], LoadError> {
    let mut v = vec3([0.0; 3]);
    read_s3d_vector3(s, &mut v);
    if s.get_error() { Err(LoadError::StreamError) } else { Ok([v.x, v.y, v.z]) }
}

impl PropRecord {
    /// Decodes the fields `PropOccupant::write` produces after the base occupant, for a record of version `ver`.
    pub fn read(s: &dyn IStream, ver: u16) -> Result<Self, LoadError> {
        let type_tag = read_u32_checked(s)?;
        let bbox_min = read_vec3_checked(s)?;
        let bbox_max = read_vec3_checked(s)?;
        let mut o = 0i8;
        if !s.get_sint8(&mut o) {
            return Err(LoadError::StreamError);
        }
        let state = read_u8_checked(s)?;
        let time_start = read_u8_checked(s)?;
        let time_end = read_u8_checked(s)?;
        // The flag is one byte, any non-zero value is true.
        let date = if read_u8_checked(s)? != 0 {
            let period = read_u32_checked(s)?;
            let duration = read_u32_checked(s)?;
            let start_day = read_u32_checked(s)?;
            let end_day = read_u32_checked(s)?;
            Some(PropDateRecord { period, duration, start_day, end_day })
        } else {
            None
        };
        let random_chance = read_u8_checked(s)?;
        let usage = read_u8_checked(s)?;
        let lot_tag = read_u32_checked(s)?.cast_signed();
        let timer_bits = if ver >= 6 { read_u8_checked(s)? } else { 15 };
        Ok(Self {
            type_tag,
            bbox_min,
            bbox_max,
            orientation: o.cast_unsigned(),
            state,
            time_start,
            time_end,
            date,
            random_chance,
            usage,
            lot_tag,
            timer_bits,
        })
    }

    /// Stores every field into the occupant's cells; a date range replaces (and drops) the previous one.
    pub fn store_into(&self, p: &PropOccupant) {
        p.type_index.set(get_prop_type_index(self.type_tag));
        p.bbox_min.set(self.bbox_min);
        p.bbox_max.set(self.bbox_max);
        p.orientation.set(self.orientation);
        p.state.set(self.state);
        p.time_start.set(self.time_start);
        p.time_end.set(self.time_end);
        if let Some(r) = self.date {
            let d = PropDateRange { period: r.period, duration: r.duration, ..PropDateRange::new() };
            d.start.set_4(r.start_day);
            d.end.set_4(r.end_day);
            *p.date_range.borrow_mut() = Some(Box::new(d));
        }
        p.random_chance.set(self.random_chance);
        p.usage.set(self.usage);
        p.lot_tag.set(self.lot_tag);
        p.timer_bits.set(self.timer_bits);
    }
}

/// The prop occupant: the fields this sheet's methods use. The vtables and the occupant and
/// exemplar property holder state before the flags byte are the other fichas'.
pub struct PropOccupant {
    /// The occupant base. Its flags byte (bit 0: in the occupant manager, bit 1: in the renderer),
    /// which this class also reads and writes directly.
    pub occ: Occupant,
    /// Bounding box minimum (x, y, z).
    pub bbox_min: Cell<[f32; 3]>,
    /// Bounding box maximum.
    pub bbox_max: Cell<[f32; 3]>,
    /// The simulator date range (`SetSimulatorDateRange`), null until a period is set.
    pub date_range: RefCell<Option<Box<PropDateRange>>>,
    /// Lot tag (-1: none).
    pub lot_tag: Cell<i32>,
    /// Index into sTypeList.
    pub type_index: Cell<u16>,
    /// Start of the time of day range, tenths of an hour.
    pub time_start: Cell<u8>,
    /// End of the time of day range.
    pub time_end: Cell<u8>,
    /// Prop timer bits (tPropTimerMask).
    pub timer_bits: Cell<u8>,
    /// Orientation (0..3).
    pub orientation: Cell<u8>,
    /// Random chance, percent.
    pub random_chance: Cell<u8>,
    /// State.
    pub state: Cell<u8>,
    /// Prop usage.
    pub usage: Cell<u8>,
}

impl Default for PropOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl PropOccupant {
    /// All fields zero: the memory the constructor (another sheet) starts from.
    pub fn zeroed() -> Self {
        Self {
            occ: Self::zeroed_occupant(),
            bbox_min: Cell::new([0.0; 3]),
            bbox_max: Cell::new([0.0; 3]),
            date_range: RefCell::new(None),
            lot_tag: Cell::new(0),
            type_index: Cell::new(0),
            time_start: Cell::new(0),
            time_end: Cell::new(0),
            timer_bits: Cell::new(0),
            orientation: Cell::new(0),
            random_chance: Cell::new(0),
            state: Cell::new(0),
            usage: Cell::new(0),
        }
    }

    /// The Occupant base with its flags byte zero, as [`Self::zeroed`] promises.
    fn zeroed_occupant() -> Occupant {
        let o = Occupant::new();
        o.set_all_flags(0);
        o
    }

    /// The occupant base's flags byte.
    fn occ_flags(&self) -> u8 {
        self.occ.get_flags().trunc::<u8>()
    }

    /// Stores the occupant base's flags byte.
    fn set_occ_flags(&self, v: u8) {
        self.occ.set_all_flags(u32::from(v));
    }

    /// Creates a prop occupant with the base occupant set up: type `0xa823821e`, zeroed bounding box, no date range, lot tag -1, type index, time of day range, timer bits, orientation, state and usage 0, and random chance 100. The concrete object is not stored; methods that need it take it as `this`. Dropping it drops only the base occupant. The date range block is freed by `shutdown`, or when it is dropped here.
    pub fn new() -> Self {
        let mut p = Self::zeroed();
        p.occ = Occupant::new();
        p.occ.set_type(OCCUPANT_TYPE_PROP);
        p.lot_tag.set(-1);
        p.random_chance.set(100);
        p
    }

    /// Increments the reference count, delegating to the base occupant's count.
    pub fn add_ref(&self) -> u32 {
        self.occ.add_ref()
    }

    /// Decrements the reference count, delegating to the base occupant's count.
    pub fn release(&self) -> u32 {
        self.occ.release()
    }

    /// If already initialized, returns true without re-initializing. Otherwise initializes the base occupant.
    pub fn init(&self, this: &dyn OccupantInterface) -> bool {
        if this.is_initialized() {
            return true;
        }
        self.occ.init(this);
        true
    }

    /// Frees the date range block, dropping its two dates, then returns the base occupant's shutdown result.
    pub fn shutdown(&self, this: &dyn OccupantInterface) -> bool {
        drop(self.date_range.borrow_mut().take());
        self.occ.shutdown(this)
    }

    /// Writes a version 6 header (u16), then the base occupant. If that succeeds, writes the prop type (its entry in the type list), the bounding box, orientation (s8), state, time of day range (u8 each), a flag for whether there is a date range (bool), then, if present, its period, duration, start and end, the random chance and usage (u8 each), the lot tag (u32) and the timer bits (u8). Returns true if the stream has no error.
    pub fn write(&self, this: &dyn OccupantInterface, s: &dyn OStream) -> bool {
        s.set_uint16(6);
        if self.occ.write(this, s) {
            let t = type_list_cell().lock().unwrap()[self.type_index.get() as usize];
            s.set_uint32(t);
            write_s3d_vector3(s, &vec3(self.bbox_min.get()));
            write_s3d_vector3(s, &vec3(self.bbox_max.get()));
            s.set_sint8(self.orientation.get().cast_signed());
            s.set_uint8(self.state.get());
            s.set_uint8(self.time_start.get());
            s.set_uint8(self.time_end.get());
            let dr = self.date_range.borrow();
            // Writes a bool as one byte.
            s.set_uint8(u8::from(dr.is_some()));
            if let Some(d) = dr.as_ref() {
                s.set_uint32(d.period);
                s.set_uint32(d.duration);
                // Writes a date as its julian day number.
                s.set_uint32(d.start.day_number());
                s.set_uint32(d.end.day_number());
            }
            drop(dr);
            s.set_uint8(self.random_chance.get());
            s.set_uint8(self.usage.get());
            s.set_uint32(self.lot_tag.get().cast_unsigned());
            s.set_uint8(self.timer_bits.get());
        }
        !s.get_error()
    }

    /// Reads the version (u16), then the base occupant. If that succeeds, reads the fields `write` produces, mapping the type through the type index lookup. Allocates a date range when the flag is set. The timer bits are read only for version 6 and later; older versions use 15. Returns true if the stream has no error. A second date range replaces the first, and the first is dropped here.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: the whole record is decoded into a plain [`PropRecord`] first and only a complete
    /// record is stored, so a bad version, a cut record or a failed base occupant never leaves a half-loaded prop. Versions
    /// above 6 are rejected.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut ver = 0u16;
        if !s.get_uint16(&mut ver) {
            return Err(LoadError::StreamError);
        }
        if ver > 6 {
            return Err(LoadError::UnsupportedVersion { expected: 6, got: u32::from(ver) });
        }
        if !self.occ.read(s) {
            // The base occupant reports a failure the stream does not flag: nothing of this record is read.
            return if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) };
        }
        let rec = PropRecord::read(s, ver)?;
        rec.store_into(self);
        Ok(())
    }

    /// Stores the prop-type index derived from `t`.
    pub fn set_prop_type(&self, t: u32) {
        self.type_index.set(get_prop_type_index(t));
    }

    /// Returns the stored random chance value.
    pub fn get_random_chance(&self) -> u32 {
        u32::from(self.random_chance.get())
    }

    /// Returns whether any of the bits in `mask` are set in the timer bitfield.
    pub fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool {
        (u32::from(self.timer_bits.get()) & mask.0) != 0
    }

    /// Returns this object's occupant interface.
    pub fn as_occupant(&self, this: &dyn PropOccupantVirtuals) -> Option<Rc<dyn OccupantInterface>> {
        this.as_occupant()
    }

    /// Always returns None; this object holds no placement properties.
    pub fn get_prop_placement_properties(&self) -> Option<Rc<PropPlacementProperties>> {
        None
    }

    /// Ignores the given placement properties; setting them has no effect.
    pub fn set_prop_placement_properties(&self, _p: Option<&Rc<PropPlacementProperties>>) {}

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PROP_OCCUPANT
    }

    /// On an animation tick, advances each animated model of the placed object by the message's elapsed time in milliseconds, multiplied by the simulator's animation time dilation (a single f32 product). Always returns true.
    pub fn do_message(&self, this: &dyn PropOccupantVirtuals, msg: &dyn Message2) -> bool {
        if msg.get_type() != MSG_ANIMATION_TICK {
            return true;
        }
        let Some(po) = this.get_placeable_object() else { return true };
        let count = po.get_model_count().cast_unsigned();
        if count != 0 {
            // The message's third data word holds the elapsed time as the bits of an f32, in milliseconds.
            let ticks = f32::from_bits(
                <msg::AnimationTick as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().elapsed_s,
            );
            let sim = ctx().simulator();
            let dilation = sim.get_animation_time_dilation();
            let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
            let mut n = count;
            po.get_models(&mut models, &mut n);
            if n != 0 {
                let dt = ticks * dilation;
                let mut i = 0usize;
                loop {
                    let m = models[i].as_ref().expect("null model (the original calls through it)");
                    if let Some(anim) = m.as_animated() {
                        anim.do_auto_frame_update(dt);
                    }
                    i += 1;
                    if n <= i.trunc::<u32>() {
                        break;
                    }
                }
            }
        }
        true
    }

    /// Adds this object to the occupant manager (timer bit 0) or removes it, leaving the renderer first. Returns true if it is already in the requested state; false if there is no occupant manager or the insert fails.
    pub fn place_in_occupant_manager(&self, this: &dyn PropOccupantVirtuals, insert: bool) -> bool {
        if (self.occ_flags() & 1 != 0) == insert {
            return true;
        }
        let Some(om) = ctx().try_occupant_manager() else { return false };
        let occ = this.as_occupant();
        if self.occ_flags() & 1 == 0 {
            if !om.insert_occupant(occ.as_ref(), 0) {
                return false;
            }
            self.set_occ_flags(self.occ_flags() | 1);
        } else {
            if self.occ_flags() & 2 != 0 {
                self.place_in_renderer(this, false);
            }
            om.remove_occupant(occ.as_ref(), false, 0);
            self.set_occ_flags(self.occ_flags() & 0xfe);
        }
        true
    }

    /// Sets timer bit 1 to track visibility and sets the placed object's visibility to match. Showing it first adds it to the occupant manager. Returns true if already in that state; false if there is no placed object.
    pub fn place_in_renderer(&self, this: &dyn PropOccupantVirtuals, show: bool) -> bool {
        if (self.occ_flags() & 2 != 0) == show {
            return true;
        }
        let Some(po) = this.get_placeable_object() else { return false };
        let v = if show {
            if self.occ_flags() & 1 == 0 {
                self.place_in_occupant_manager(this, true);
            }
            self.occ_flags() | 2
        } else {
            self.occ_flags() & 0xfd
        };
        self.set_occ_flags(v);
        po.set_visibility(show);
        true
    }

    /// Writes the position: the centre of the bounding box in x and z, and its bottom in y.
    pub fn get_position(&self, out: &mut [f32; 3]) {
        let (lo, hi) = (self.bbox_min.get(), self.bbox_max.get());
        out[0] = f32::midpoint(lo[0], hi[0]);
        out[1] = lo[1];
        out[2] = f32::midpoint(lo[2], hi[2]);
    }

    /// Moves the bounding box to the given position, keeping its size: half extents in x and z, height in y.
    pub fn set_position(&self, p: &[f32; 3]) {
        let (lo, hi) = (self.bbox_min.get(), self.bbox_max.get());
        let hx = (hi[0] - lo[0]) * 0.5;
        let h = hi[1] - lo[1];
        let hz = (hi[2] - lo[2]) * 0.5;
        self.bbox_min.set([p[0] - hx, p[1], p[2] - hz]);
        self.bbox_max.set([hx + p[0], h + p[1], hz + p[2]]);
    }

    pub fn get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        *lo = self.bbox_min.get();
        *hi = self.bbox_max.get();
    }

    pub fn set_bounding_box(&self, lo: &[f32; 3], hi: &[f32; 3]) {
        self.bbox_min.set(*lo);
        self.bbox_max.set(*hi);
    }

    /// Returns the prop type, looked up in the type list by the stored index.
    pub fn get_prop_type(&self) -> u32 {
        type_list_cell().lock().unwrap()[self.type_index.get() as usize]
    }

    /// Returns the stored orientation byte, sign-extended.
    pub fn get_orientation(&self) -> u32 {
        i32::from(self.orientation.get().cast_signed()).cast_unsigned()
    }

    /// Clamps the orientation to 0..=3 and stores it; always returns true.
    pub fn set_orientation(&self, o: i32) -> bool {
        let v = o.max(0);
        self.orientation.set(if v >= 3 { 3 } else { v.trunc::<u8>() });
        true
    }

    /// Stores a new state. When the object is initialized, posts message 0xe9c86ddb carrying this object and the new state. If the object has property 0x4a70d491, also sets the frame of every animated model to the state.
    pub fn set_state(&self, this: &dyn PropOccupantVirtuals, state: u32) {
        if u32::from(self.state.get()) == state {
            return;
        }
        self.state.set(state.trunc::<u8>());
        if this.is_initialized() {
            // SetVoid1(this): a stable handle (the object's address), never dereferenced.
            // B0343: the prop goes in as its PropOccupantInterface, the face the receivers read.
            let m = msg::PropStateChanged {
                prop_ptr: std::ptr::from_ref::<Self>(self) as u64,
                prop: this.as_prop_face(),
                state,
            };
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
            framework::message2::post::<msg::PropStateChanged>(&*ms2, &m, false);
        }
        if !this.has_property(PROP_STATE_ANIMATED) {
            return;
        }
        let Some(po) = this.get_placeable_object() else { return };
        let count = po.get_model_count().cast_unsigned();
        if count != 0 {
            let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
            let mut n = count;
            po.get_models(&mut models, &mut n);
            if n != 0 {
                let mut i = 0usize;
                loop {
                    let m = models[i].as_ref().expect("null model (the original calls through it)");
                    if let Some(anim) = m.as_animated() {
                        anim.set_frame(state.cast_signed());
                    }
                    i += 1;
                    if n <= i.trunc::<u32>() {
                        break;
                    }
                }
            }
        }
    }

    /// Returns the stored state.
    pub fn get_state(&self) -> u32 {
        u32::from(self.state.get())
    }

    /// Stores both ends of the time-of-day range, each multiplied by 10, truncated, and kept as the low byte. A valid range sets timer bit 1 when the simulation's 24-hour clock time (hour plus minute divided by 60) lies within it.
    pub fn set_time_of_day_range(&self, this: &dyn PropOccupantVirtuals, start: f32, end: f32) {
        self.time_start.set(cvttss2si(start * 10.0).trunc::<u8>());
        let e10 = 10.0f32 * end;
        self.time_end.set(cvttss2si(e10).trunc::<u8>());
        if end >= 0.0 && start >= 0.0 && start != end {
            let clock = sp_24_hour_clock();
            let hour = clock.get_hour().to_f32_lossy();
            let minute = clock.get_minute();
            let now = minute.to_f32_lossy() / 60.0 + hour;
            let inside = now >= start && end >= now;
            self.set_prop_timer_state(this, PropOccupantPropTimerMask::TIME_OF_DAY, inside);
        }
    }

    pub fn get_time_of_day_range(&self, start: &mut f32, end: &mut f32) {
        *start = f32::from(self.time_start.get()) * 0.1;
        *end = f32::from(self.time_end.get()) * 0.1;
    }

    /// Period 0 deletes the range. Otherwise the range (allocated on first use) gets the period and a duration (0 becomes 1). Its start is the month and day in the simulation date's year, or the next year if that is before the simulation date, and its end is start plus duration. Timer bit 2 is set when the simulation date is within start and end, inclusive. The simulator and its date are assumed present; no null check is made.
    pub fn set_simulator_date_range(
        &self,
        this: &dyn PropOccupantVirtuals,
        period: u32,
        duration: u32,
        month: u8,
        day: u8,
    ) {
        self.set_simulator_date_range_on(this, period, duration, month, day, || {
            ctx().simulator().get_sim_date().expect("cISC4Simulator::GetSimDate (no null check in the original)")
        });
    }

    /// The body of [`Self::set_simulator_date_range`], with the simulator's date as `sim`,
    /// called at the point the original calls it.
    pub fn set_simulator_date_range_on(
        &self,
        this: &dyn PropOccupantVirtuals,
        period: u32,
        duration: u32,
        month: u8,
        day: u8,
        sim_date: impl FnOnce() -> Rc<dyn DateInterface>,
    ) {
        if period == 0 {
            // ~SharedDate x2 + operator delete; f88 = null.
            self.date_range.borrow_mut().take();
            return;
        }
        {
            let mut slot = self.date_range.borrow_mut();
            let r = slot.get_or_insert_with(|| Box::new(PropDateRange::new()));
            r.period = period;
            r.duration = if duration != 0 { duration } else { 1 };
        }
        let sim = sim_date();
        let (m, d) = (u32::from(month), u32::from(day));
        let on = {
            let slot = self.date_range.borrow();
            let r = slot.as_ref().expect("+0x88 was just allocated");
            let y = DateInterface::year(&*sim);
            r.start.set_2(m, d, y);
            if DateInterface::lt(&r.start, &*sim) {
                let y = DateInterface::year(&*sim);
                r.start.set_2(m, d, y.wrapping_add(1));
            }
            // A date of `start + duration`, assigned to the end (its julian day).
            r.end.set_4(DateInterface::add_days(&r.start, r.duration.cast_signed()));
            if DateInterface::ge(&*sim, &r.start) { DateInterface::le(&*sim, &r.end) } else { false }
        };
        this.set_prop_timer_state(PropOccupantPropTimerMask::SIMULATOR_DATE, on);
    }

    /// Stores the random chance value.
    pub fn set_random_chance(&self, c: u8) {
        self.random_chance.set(c);
    }

    /// Returns the timer bitfield.
    pub fn get_prop_timer_bitfield(&self) -> u32 {
        u32::from(self.timer_bits.get())
    }

    /// Sets or clears the given timer bits. When the low four bits all become set, the state changes to 0 only if a uniform random roll from 0 to 99 is below the random chance; this is the only random draw. When they stop all being set, the state becomes 1.
    pub fn set_prop_timer_state(&self, this: &dyn PropOccupantVirtuals, mask: PropOccupantPropTimerMask, on: bool) {
        let cur = u32::from(self.timer_bits.get());
        let was_all = cur & 0xf == 0xf;
        let new = if on { cur | mask.0 } else { cur & !mask.0 };
        self.timer_bits.set(new.trunc::<u8>());
        let all = new & 0xf == 0xf;
        if was_all == all {
            return;
        }
        if all {
            let r = RANDOM.lock().unwrap().random_uint32_uniform(100);
            if r >= u32::from(self.random_chance.get()) {
                return;
            }
            this.set_state(0);
        } else {
            this.set_state(1);
        }
    }

    /// For a range with a non-zero period: when bit 2 is off and the date has reached the start, turns it on and advances the start by one period (for a 365-day period, the same month and day in the next year). When bit 2 is on and the date has reached the end, turns it off and sets end to start plus duration. Bit 2 is read and written through the virtual interface, and re-read between the two checks.
    pub fn tick_simulator_date(&self, this: &dyn PropOccupantVirtuals, date: &dyn DateInterface) {
        match &*self.date_range.borrow() {
            Some(r) if r.period != 0 => {}
            _ => return,
        }
        let mask = PropOccupantPropTimerMask::SIMULATOR_DATE;
        if !this.get_prop_timer_state(mask) {
            let started = {
                let slot = self.date_range.borrow();
                DateInterface::ge(date, &slot.as_ref().expect("+0x88").start)
            };
            if started {
                this.set_prop_timer_state(mask, true);
                let slot = self.date_range.borrow();
                let r = slot.as_ref().expect("+0x88");
                if r.period == 365 {
                    let (m, d, y) = r.start.mdy();
                    r.start.set_2(m, d, y.wrapping_add(1));
                    return;
                }
                r.start.add_assign_days(r.period.cast_signed());
                return;
            }
        }
        if !this.get_prop_timer_state(mask) {
            return;
        }
        let ended = {
            let slot = self.date_range.borrow();
            DateInterface::ge(date, &slot.as_ref().expect("+0x88").end)
        };
        if !ended {
            return;
        }
        this.set_prop_timer_state(mask, false);
        let slot = self.date_range.borrow();
        let r = slot.as_ref().expect("+0x88");
        r.end.set_4(DateInterface::add_days(&r.start, r.duration.cast_signed()));
    }

    /// Returns false when the tag is -1 (unset); otherwise writes the tag to `out`.
    pub fn get_lot_tag(&self, out: &mut u32) -> bool {
        if self.lot_tag.get() == -1 {
            return false;
        }
        *out = self.lot_tag.get().cast_unsigned();
        true
    }

    /// Stores the lot tag.
    pub fn set_lot_tag(&self, t: u32) {
        self.lot_tag.set(t.cast_signed());
    }

    /// Returns the prop usage.
    pub fn get_prop_usage(&self) -> u32 {
        u32::from(self.usage.get())
    }

    /// Stores the prop usage.
    pub fn set_prop_usage(&self, u: u8) {
        self.usage.set(u);
    }
}

/// The prop occupant as a COM object, exposing the prop-occupant, message-target, occupant and serializable interfaces. The property-holder interfaces come from the occupant base's holder, reached through `AsPropertyHolder` and the interface lookup. Structural difference: one Rc answers every interface.
pub struct PropOccupantObject {
    me: Weak<PropOccupantObject>,
    pub prop: PropOccupant,
}

impl PropOccupantObject {
    /// Creates a new prop occupant by delegating to [`PropOccupant::new`]. The Rc owns the object, which passes itself to methods that make virtual calls.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), prop: PropOccupant::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PropOccupant outside its Rc")
    }
}

impl PropOccupantVirtuals for PropOccupantObject {
    framework::delegate! { to self.prop.occ;
        fn is_initialized(&self) -> bool;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
    }
    fn has_property(&self, id: u32) -> bool {
        PropertyHolderInterface::has_property(&**self.prop.occ.holder(), id)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.prop;
        fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool;
    }
    framework::delegate! { to self.prop, hooks self;
        fn set_state(&self, state: u32);
        fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool);
    }
}

impl framework::message2::MessageTarget2Interface for PropOccupantObject {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Message-target entry point, which forwards to the shared message handling.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.prop.do_message(self, &**msg)
    }
}

impl Object for PropOccupantObject {
    // Interface lookup order: the message target, this object, then the occupant base's interfaces (serializable, occupant, property holder).
    framework::interfaces! { PropOccupantObject {
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by delegating to the prop's reference counter.
            framework::refcount::Op::AddRef => self.prop.add_ref(),
            // Releases a reference by delegating to the prop's reference counter.
            framework::refcount::Op::Release => self.prop.release(),
            framework::refcount::Op::Get => self.prop.occ.ref_count(),
        }
    }
}

/// The prop occupant interface of this object.
impl av_iface::PropOccupantInterface for PropOccupantObject {
    framework::delegate! { to self.prop;
        fn set_bounding_box(&self, min: &[f32; 3], max: &[f32; 3]);
    }
    framework::delegate! { to self.prop, hooks self;
        fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    }
    /// Always returns `None`. The placement properties type is defined in the `av_iface` crate, so the return type is named here directly.
    fn get_prop_placement_properties(&self) -> Option<Rc<av_iface::PropPlacementProperties>> {
        None
    }
    /// Setting placement properties is a no-op.
    fn set_prop_placement_properties(&self, _a0: Option<&Rc<av_iface::PropPlacementProperties>>) {}
    framework::delegate! { to self.prop;
        fn get_prop_type(&self) -> u32;
        fn set_prop_type(&self, prop_type: u32);
        fn get_orientation(&self) -> u32;
        fn set_orientation(&self, orientation: i32) -> bool;
        fn get_state(&self) -> u32;
        fn get_time_of_day_range(&self, out_start: &mut f32, out_end: &mut f32);
        fn set_random_chance(&self, random_chance: u8);
        fn get_random_chance(&self) -> u32;
        fn get_prop_timer_bitfield(&self) -> u32;
        fn get_prop_timer_state(&self, prop_timer_mask: PropOccupantPropTimerMask) -> bool;
        fn get_prop_usage(&self) -> u32;
        fn set_prop_usage(&self, prop_usage: u8);
    }
    framework::delegate! { to self.prop, hooks self;
        fn set_state(&self, state: u32);
        fn set_time_of_day_range(&self, start: f32, duration: f32);
        fn set_simulator_date_range(&self, start: u32, duration: u32, month: u8, day: u8);
        fn tick_simulator_date(&self, date: &dyn DateInterface);
        fn set_prop_timer_state(&self, prop_timer_mask: PropOccupantPropTimerMask, prop_timer_state: bool);
    }
}

/// Implements the serialization interface.
impl Serializable for PropOccupantObject {
    fn write(&self, s: &dyn OStream) -> bool {
        self.prop.write(self, s)
    }
    framework::delegate! { to self.prop;
        fn read(&self, s: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

/// Implements the occupant interface. Init, Shutdown, position, bounding box and lot tag are overridden here; all other methods come from the embedded occupant base.
impl OccupantInterface for PropOccupantObject {
    fn as_prop_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PropOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PropOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    fn init(&self) -> bool {
        self.prop.init(self)
    }
    fn shutdown(&self) -> bool {
        self.prop.shutdown(self)
    }
    framework::delegate! { to self.prop.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    framework::delegate! { to self.prop;
        fn get_position(&self, out_position: &mut [f32; 3]);
        fn set_position(&self, vector: &[f32; 3]);
        fn get_bounding_box(&self, out_corner_min: &mut [f32; 3], out_corner_max: &mut [f32; 3]);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
        self.prop.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.prop.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, value: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, message_kind: u32, message_arg: u32) {
        self.prop.occ.post_occupant_message(self, message_kind, message_arg);
    }
    fn get_highlight(&self) -> i32 {
        self.prop.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.prop.occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, show: bool, show_flag: bool) {
        self.prop.occ.set_visibility(self, show, show_flag);
    }
    framework::delegate! { to self.prop.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.prop.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.prop.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]);
    }
    framework::delegate! { to self.prop;
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.prop.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.prop.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, value: u32) {
        self.prop.occ.clear_flag(self, value);
    }
    framework::delegate! { to self.prop.occ;
        fn is_flag_set(&self, flag_set: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

#[cfg(test)]
mod t_lib_43_tests {
    use super::*;
    use av_iface::PropOccupantInterface;

    /// Defaults checked by this test: prop type -1474067938 (0xa823821e), lot tag -1 which
    /// `get_lot_tag` reports as unset (returns false), random chance 100, and a zeroed bounding box.
    /// Interface IDs are looked up through `query_interface`: 0x2977aa47 for this type, 0x452294aa
    /// for the message target base, and 0x26bb767e for the occupant base.
    #[test]
    fn prop_occupant_object_ctor_and_faces() {
        let obj = PropOccupantObject::new();
        let p = framework::object::RoleLookup::role::<dyn PropOccupantInterface>(&obj).expect("0x2977aa47");
        // the typed accessor answers with the same object as the interface lookup
        assert!(std::ptr::addr_eq(Rc::as_ptr(&obj.as_prop_occupant().expect("as_prop_occupant")), Rc::as_ptr(&p)));
        assert!(Rc::clone(&obj).by_id(IID_PROP_MESSAGE_TARGET2).is_some());
        assert!(framework::object::RoleLookup::role::<dyn OccupantInterface>(&obj).is_some());
        let occ = p.as_occupant().expect("AsOccupant");
        assert_eq!(occ.get_type(), 0xa823821e);
        let mut tag = 7u32;
        assert!(!occ.get_lot_tag(&mut tag));
        assert_eq!(tag, 7);
        assert_eq!(p.get_random_chance(), 100);
        assert_eq!(p.get_prop_usage(), 0);
        assert_eq!(p.get_prop_timer_bitfield(), 0);
        let (mut lo, mut hi) = ([9.0f32; 3], [9.0f32; 3]);
        occ.get_bounding_box(&mut lo, &mut hi);
        assert_eq!((lo, hi), ([0.0; 3], [0.0; 3]));
        assert!(obj.prop.date_range.borrow().is_none());
        assert_eq!(Serializable::get_gzclsid(&*obj), 0x2977aa47);
    }
}

// Layout note: TerrainDecal, VisualEffect and AutomataController put their own interface table first and the base occupant at offset 8, so their fields sit 8 bytes after the base's. The base's occupant bytes at 0x62/0x63 become 0x6a/0x6b, and its state byte at 0x9b becomes 0xa3.
// BurntBuilding has the base occupant at offset 0 and a virtual-base 3D model instance at 0xa0.
// Allocation sizes for these four types are 0xe0, 0xe8, 0x128 and 0xe0 bytes. In this port the `Rc` owns the memory.

use av_iface::{
    AnimationTickManagerInterface, AutomataControllerInterface, BoundingBox, OverlayManagerDecalInfo,
    OverlayManagerInterface, PersistResourceKey, PropOccupantTerrainDecalCompletionAction, PropertyHolderInterface,
    TerrainViewOverlayManagerType, TextureBindingRef, Transform, Vector2, VisualEffectInterface,
    VisualEffectTransitionType,
};
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::cast::*;
use framework::message2::TargetRef;

/// The calls the four subclasses make through their own vtables. The most-derived object answers
/// them (the same object may override them) and is passed as `this` (it is also the
/// PropOccupant base's hooks, hence the supertrait); a subclass only
/// asks what its original calls, the rest stay unreachable in its implementor.
pub trait PropSubclassVirtuals: PropOccupantVirtuals {
    /// The occupant subobject is at offset 0x18 (0x10 in `BurntBuilding`). Its `IsInitialized` (slot 5) and `AsPropertyHolder` (slot 6) entries, and the arguments its `Init` takes, are noted here.
    fn occupant(&self) -> Rc<dyn OccupantInterface>;
    /// The message target subobject the animation tick manager holds.
    fn message_target(&self) -> Option<TargetRef>;
    /// Primary slot 1, `AddRef`.
    fn add_ref(&self) -> u32;
    /// Primary slot 2, Release.
    fn release(&self) -> u32;
    fn get_position(&self, p: &mut [f32; 3]);
    fn set_position(&self, p: &[f32; 3]);
    fn get_orientation(&self) -> u32;
    fn shutdown(&self) -> bool;
    /// Starts the effect (sheet R-O0-05b).
    fn start_effect(&self, b: bool) -> bool;
    /// Stops the effect (sheet R-O0-05b).
    fn stop_effect(&self, b: bool) -> bool;
    /// The primary `AutomataController` face: `activate_controller(bool)`.
    fn activate_controller(&self, b: bool);
    /// `BurntBuilding`: the ModelInstanceBasic subobject (`this + vbase offset`).
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>>;
}

/// Looks up the animation tick manager service, typed via `sl_accessor`.
fn animation_tick_manager() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    crate::sl_accessor::atm_typed()
}

/// The priority the decal registers with the animation tick manager (`movl $0xc0, %edx`).
pub const DECAL_TICK_PRIORITY: u32 = 192;

/// Looks up the property by id and reads its value as a `u32`.
fn prop_value_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// Looks up the property by id, reads its value as a string, and returns true.
fn prop_value_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value().get_val_string(out);
            true
        }
        None => false,
    }
}

/// Looks up the property by id and fills the vector with the value's floats, sized from its count.
fn prop_value_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    let n = v.get_count() as usize;
    out.clear();
    out.extend_from_slice(&v.float32_values());
    out.resize(n, 0.0);
    true
}

/// The occupant size property both Init read (`662775824`): three floats, 16 each without it.
pub const PROP_OCCUPANT_SIZE: u32 = 0x2781_2810;
/// Default of each size component (`1098907648` = 16.0f).
const DEFAULT_OCCUPANT_SIZE: f32 = 16.0;

/// Builds the box from the size property that both Init paths set, keeping the current position: it reads the position, sets the box to (0,0,0)-(size), then writes the position back.
fn set_box_from_size(prop: &PropOccupant, vt: &dyn PropSubclassVirtuals, size: [f32; 3]) {
    let mut pos = [0.0f32; 3];
    vt.get_position(&mut pos);
    prop.bbox_min.set([0.0, 0.0, 0.0]);
    prop.bbox_max.set(size);
    vt.set_position(&pos);
}

/// Reads a 2D vector from the stream as two f32 values, x then y, matching the writer's order.
fn read_s3d_vector2(s: &dyn IStream, v: &mut Vector2) {
    s.get_float32(&mut v.x);
    s.get_float32(&mut v.y);
}

// ---- PropOccupantTerrainDecal -------------------------------------------------------------

/// The class ID reported for the terrain decal prop occupant.
pub const CLSID_PROP_OCCUPANT_TERRAIN_DECAL: u32 = 0x2977_aa48;
/// Scales the fade tick's milliseconds to seconds.
const DECAL_FADE_TICK_SCALE: f32 = 0.001;

/// Terrain decal prop occupant, 0xe0 bytes. Its constructor is [`Self::new`]. Its destructor releases the overlay manager and drops the base occupant's fields.
pub struct PropOccupantTerrainDecal {
    /// The base `PropOccupant`.
    pub prop: PropOccupant,
    /// The overlay id (-1: none).
    pub decal_id: Cell<i32>,
    /// The texture key (type, group, instance).
    pub texture: Cell<[u32; 3]>,
    /// Decal size.
    pub size: Cell<f32>,
    /// Centre (x, z).
    pub center: Cell<[f32; 2]>,
    /// Opacity.
    pub opacity: Cell<f32>,
    /// The fade's current value.
    pub fade_value: Cell<f32>,
    /// The fade's target.
    pub fade_target: Cell<f32>,
    /// The fade's rate per second.
    pub fade_rate: Cell<f32>,
    /// A completion action, stored as a signed byte.
    pub completion: Cell<i8>,
    /// Holds a reference to itself (set when the opacity fade is told to remove the occupant).
    pub self_ref: Cell<u8>,
    /// Registered with the animation tick manager.
    pub ticking: Cell<u8>,
    /// The terrain overlay manager.
    pub overlay: RefCell<Option<Rc<dyn OverlayManagerInterface>>>,
}

impl Default for PropOccupantTerrainDecal {
    fn default() -> Self {
        Self::new()
    }
}

impl PropOccupantTerrainDecal {
    /// Starts from the base occupant with decal id -1, key and size 0, centre at the origin, opacity 1, and a fade from 1 to 0 at rate 1. The three flag bytes are 0 and there is no overlay manager.
    pub fn new() -> Self {
        Self {
            prop: PropOccupant::new(),
            decal_id: Cell::new(-1),
            texture: Cell::new([0; 3]),
            size: Cell::new(0.0),
            center: Cell::new([0.0; 2]),
            opacity: Cell::new(1.0),
            fade_value: Cell::new(1.0),
            fade_target: Cell::new(0.0),
            fade_rate: Cell::new(1.0),
            completion: Cell::new(0),
            self_ref: Cell::new(0),
            ticking: Cell::new(0),
            overlay: RefCell::new(None),
        }
    }

    fn key(&self) -> PersistResourceKey {
        let [type_id, group_id, instance_id] = self.texture.get();
        PersistResourceKey { type_id, group_id, instance_id }
    }

    fn overlay(&self) -> Option<Rc<dyn OverlayManagerInterface>> {
        self.overlay.borrow().clone()
    }

    /// Adds a reference, delegating to the base occupant's reference count.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Releases a reference, delegating to the base occupant's reference count.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// The class ID of the terrain decal prop occupant.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PROP_OCCUPANT_TERRAIN_DECAL
    }

    /// Returns true if already initialized. If the decal was not loaded from a stream, resets the box to -16..16 and the fade rate to 0. Then initializes the base occupant if it is not yet initialized. A loaded decal that was ticking re-registers with the animation tick manager at priority 192. Returns true.
    pub fn init(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if occ.is_initialized() {
            return true;
        }
        if self.prop.occ.state_byte() & 2 == 0 {
            self.prop.bbox_min.set([-16.0, -16.0, -16.0]);
            self.prop.bbox_max.set([16.0, 16.0, 16.0]);
            self.fade_rate.set(0.0);
        }
        if !occ.is_initialized() {
            self.prop.occ.init(&*occ);
        }
        if self.prop.occ.state_byte() & 2 == 0 || self.ticking.get() == 0 {
            return true;
        }
        let Some(atm) = animation_tick_manager() else { return true };
        atm.add_tickable_object(this.message_target().as_ref(), DECAL_TICK_PRIORITY);
        true
    }

    /// Returns true if not initialized. Otherwise removes the overlay and drops the overlay manager, clears the texture instance, shuts down the base occupant, leaves the animation tick manager, and releases the self-reference taken by the fade setter. Returns true.
    pub fn shutdown(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if !occ.is_initialized() {
            return true;
        }
        if let Some(om) = self.overlay() {
            om.remove_overlay(self.decal_id.get().cast_unsigned());
            self.decal_id.set(-1);
            *self.overlay.borrow_mut() = None;
        }
        let mut t = self.texture.get();
        t[2] = 0;
        self.texture.set(t);
        self.prop.shutdown(&*occ);
        if self.ticking.get() != 0 {
            if let Some(atm) = animation_tick_manager() {
                atm.remove_tickable_object(this.message_target().as_ref(), DECAL_TICK_PRIORITY);
            }
            self.ticking.set(0);
        }
        if self.self_ref.get() == 0 {
            return true;
        }
        this.release();
        self.self_ref.set(0);
        true
    }

    /// Writes format version 3, then the base occupant's data, then the decal id, key, size, centre, opacity, fade (value, target, rate), completion action as a byte, and the two flag bytes. Returns whether the stream has no error.
    pub fn write(&self, this: &dyn PropSubclassVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let occ = this.occupant();
        if self.prop.write(&*occ, s) {
            s.set_uint32(self.decal_id.get().cast_unsigned());
            crate::load_save_help::write_resource_key(s, &self.key());
            s.set_float32(self.size.get());
            let c = self.center.get();
            crate::load_save_help::write_s3d_vector2(s, &Vector2 { x: c[0], y: c[1] });
            s.set_float32(self.opacity.get());
            s.set_float32(self.fade_value.get());
            s.set_float32(self.fade_target.get());
            s.set_float32(self.fade_rate.get());
            s.set_sint8(self.completion.get());
            s.set_uint8(self.self_ref.get());
            s.set_uint8(self.ticking.get());
        }
        !s.get_error()
    }

    /// Reads the version, which must be 3 or the read fails. Then reads the base occupant's data, failing if that fails, then the fields that Write produces. Returns whether the stream has no error. If the stream fails early, the version and decal id are read as 0.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return false;
        }
        if !self.prop.read(s) {
            return false;
        }
        let mut id = 0u32;
        s.get_uint32(&mut id);
        self.decal_id.set(id.cast_signed());
        let mut k = self.key();
        crate::load_save_help::read_resource_key(s, &mut k);
        self.texture.set([k.type_id, k.group_id, k.instance_id]);
        let mut f = self.size.get();
        s.get_float32(&mut f);
        self.size.set(f);
        let c = self.center.get();
        let mut v = Vector2 { x: c[0], y: c[1] };
        read_s3d_vector2(s, &mut v);
        self.center.set([v.x, v.y]);
        for cell in [&self.opacity, &self.fade_value, &self.fade_target, &self.fade_rate] {
            let mut f = cell.get();
            s.get_float32(&mut f);
            cell.set(f);
        }
        let mut c8 = self.completion.get();
        s.get_sint8(&mut c8);
        self.completion.set(c8);
        for cell in [&self.self_ref, &self.ticking] {
            let mut b = cell.get();
            s.get_uint8(&mut b);
            cell.set(b);
        }
        !s.get_error()
    }

    /// Handles only the animation tick message and returns false for others. With an overlay that is in the renderer (flag bit 1) and a nonzero fade rate, advances the fade value by 0.001 * rate * dt + value, where dt is the tick delta read as a float from the message. While (value - target) * rate is negative, the opacity follows the fade value. When the fade finishes, the completion action runs: 0 keeps the overlay at its current opacity, 1 removes the overlay, and 2 removes the occupant from the occupant manager and shuts it down if initialized. Returns true.
    pub fn do_message(&self, this: &dyn PropSubclassVirtuals, msg: &dyn Message2) -> bool {
        if msg.get_type() != MSG_ANIMATION_TICK {
            return false;
        }
        let dt = f32::from_bits(
            <msg::AnimationTick as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().elapsed_s,
        );
        let id = self.decal_id.get();
        if id == -1 || self.prop.occ.get_flags() & 2 == 0 {
            return true;
        }
        let rate = self.fade_rate.get();
        if rate == 0.0 {
            return true;
        }
        let v = DECAL_FADE_TICK_SCALE * rate * dt + self.fade_value.get();
        self.fade_value.set(v);
        let d = (v - self.fade_target.get()) * rate;
        let om = || self.overlay().expect("overlay manager (+0xd8): a null call in the original");
        if d >= 0.0 {
            match self.completion.get() {
                0 => {}
                1 => {
                    om().remove_overlay(id.cast_unsigned());
                    *self.overlay.borrow_mut() = None;
                    self.decal_id.set(-1);
                    return true;
                }
                2 => {
                    if !this.occupant().is_initialized() {
                        return true;
                    }
                    self.prop.place_in_occupant_manager(this, false);
                    this.shutdown();
                    return true;
                }
                _ => return true,
            }
        } else {
            self.opacity.set(v);
        }
        om().set_overlay_alpha(id.cast_unsigned(), self.opacity.get());
        true
    }

    /// Sets the centre from the x and z components, updates the base position, and updates the overlay's decal info with the centre and size.
    pub fn set_position(&self, p: &[f32; 3]) {
        self.center.set([p[0], p[2]]);
        self.prop.set_position(p);
        let Some(om) = self.overlay() else { return };
        let id = self.decal_id.get().cast_unsigned();
        let mut info = OverlayManagerDecalInfo::default();
        om.decal_info(id, &mut info);
        let c = self.center.get();
        info.x = c[0];
        info.y = c[1];
        info.arg1 = self.size.get();
        om.update_decal_info(id, &info);
    }

    /// Stores the size and key, and sets the overlay box to half the size in x and z and -0.1 to 0.1 in y.
    pub fn set_decal_texture(&self, key: &PersistResourceKey, size: f32) {
        self.size.set(size);
        self.texture.set([key.type_id, key.group_id, key.instance_id]);
        let h = size * 0.5;
        // -1110651699 and 1036831949: the bits of -0.1f and 0.1f.
        self.prop.bbox_min.set([-h, f32::from_bits(0xbdcc_cccd), -h]);
        self.prop.bbox_max.set([h, f32::from_bits(0x3dcc_cccd), h]);
    }

    /// Stores the opacity and sets the overlay's alpha to match.
    pub fn set_opacity(&self, a: f32) {
        self.opacity.set(a);
        if let Some(om) = self.overlay() {
            om.set_overlay_alpha(self.decal_id.get().cast_unsigned(), a);
        }
    }

    /// Starts a fade from `from` to `to` over `time`, with rate (to - from) / time in f32, and the given completion action. When the action is `REMOVE_OCCUPANT`, takes a reference to itself once. Then registers with the animation tick manager once.
    pub fn set_opacity_fade(
        &self,
        this: &dyn PropSubclassVirtuals,
        time: f32,
        action: PropOccupantTerrainDecalCompletionAction,
        from: f32,
        to: f32,
    ) {
        self.fade_value.set(from);
        self.fade_target.set(to);
        self.fade_rate.set((to - from) / time);
        self.completion.set((action.0.trunc::<u8>()).cast_signed());
        if action.0 == 2 && self.self_ref.get() == 0 {
            this.add_ref();
            self.self_ref.set(1);
        }
        let Some(atm) = animation_tick_manager() else { return };
        if self.ticking.get() != 0 {
            return;
        }
        atm.add_tickable_object(this.message_target().as_ref(), DECAL_TICK_PRIORITY);
        self.ticking.set(1);
    }

    /// Stores the size and updates the overlay's decal info.
    pub fn set_decal_size(&self, size: f32) {
        self.size.set(size);
        let Some(om) = self.overlay() else { return };
        let id = self.decal_id.get().cast_unsigned();
        let mut info = OverlayManagerDecalInfo { x: 0.0, y: 0.0, ..Default::default() };
        om.decal_info(id, &mut info);
        info.arg1 = self.size.get();
        om.update_decal_info(id, &info);
    }

    /// When the in-renderer bit (bit 1) changes: without an overlay manager, turning it on with a texture instance and a positive size creates one from the terrain view's overlay manager (type 0 if |rate| as a double is below 0.1, else 2), adds the decal, and sets its alpha. With a manager, enables or disables the overlay to match. Then forwards the flags to the base occupant.
    pub fn set_all_flags(&self, f: u32) {
        let b = f.trunc::<u8>();
        if (self.prop.occ.get_flags().trunc::<u8>() ^ b) & 2 != 0 {
            match self.overlay() {
                None => {
                    if b & 2 != 0 && self.texture.get()[2] != 0 && self.size.get() > 0.0 {
                        let rate = f64::from(self.fade_rate.get().abs());
                        let view =
                            crate::sl_accessor::terrain_view().expect("SL::TerrainView(): a null call in the original");
                        let ty = if rate < 0.1 { 0 } else { 2 };
                        let om = view.get_overlay_manager(TerrainViewOverlayManagerType(ty));
                        *self.overlay.borrow_mut() = om;
                        let om = self.overlay().expect("overlay manager: a null call in the original");
                        let c = self.center.get();
                        let id = om.add_decal_key(&self.key(), &Vector2 { x: c[0], y: c[1] }, self.size.get(), 0.0);
                        self.decal_id.set(id);
                        om.set_overlay_alpha(id.cast_unsigned(), self.opacity.get());
                    }
                }
                Some(om) => om.set_overlay_enabled(self.decal_id.get().cast_unsigned(), (f & 2) >> 1 != 0),
            }
        }
        self.prop.occ.set_all_flags(f);
    }
}

/// The terrain decal as a COM object: the [`PropOccupantTerrainDecal`] with
/// the faces it exposes (`PropOccupantTerrainDecalInterface`, `PropOccupantInterface`, the message target
/// interface, `OccupantInterface`, `Serializable`; the property holder is the base occupant's).
/// The decal's overrides (Init, Shutdown, Write, Read, `AddRef`, Release, The interface lookup,
/// `DoMessage`, `SetPosition`, `SetAllFlags`, `GetCLSID`) answer in every face, the
/// rest is the base occupant's.
/// Unlike the original game, one Rc answers every face.
pub struct TerrainDecalObject {
    me: Weak<TerrainDecalObject>,
    pub decal: PropOccupantTerrainDecal,
}

impl TerrainDecalObject {
    /// The complete constructor delegates to the base constructor ([`PropOccupantTerrainDecal::new`]). The Rc owns the allocation, and the object passes itself as the hooks for both the subclass and the base occupant.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), decal: PropOccupantTerrainDecal::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PropOccupantTerrainDecal outside its Rc")
    }

    fn prop(&self) -> &PropOccupant {
        &self.decal.prop
    }
}

impl PropSubclassVirtuals for TerrainDecalObject {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn message_target(&self) -> Option<TargetRef> {
        Some(self.me() as TargetRef)
    }
    fn add_ref(&self) -> u32 {
        self.decal.add_ref()
    }
    fn release(&self) -> u32 {
        self.decal.release()
    }
    fn get_position(&self, p: &mut [f32; 3]) {
        self.prop().get_position(p);
    }
    fn set_position(&self, p: &[f32; 3]) {
        self.decal.set_position(p);
    }
    fn get_orientation(&self) -> u32 {
        self.prop().get_orientation()
    }
    fn shutdown(&self) -> bool {
        self.decal.shutdown(self)
    }
    fn start_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantTerrainDecal has no StartEffect")
    }
    fn stop_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantTerrainDecal has no StopEffect")
    }
    fn activate_controller(&self, _b: bool) {
        unreachable!("cSC4PropOccupantTerrainDecal has no ActivateController")
    }
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("cSC4PropOccupantTerrainDecal has no cS3DModelInstanceBasic")
    }
}

impl PropOccupantVirtuals for TerrainDecalObject {
    framework::delegate! { to self.prop().occ;
        fn is_initialized(&self) -> bool;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
    }
    fn has_property(&self, id: u32) -> bool {
        PropertyHolderInterface::has_property(&**self.prop().occ.holder(), id)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.prop();
        fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool;
    }
    framework::delegate! { to self.prop(), hooks self;
        fn set_state(&self, state: u32);
        fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool);
    }
}

impl framework::message2::MessageTarget2Interface for TerrainDecalObject {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Message entry point, delegating to `do_message`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.decal.do_message(self, &**msg)
    }
}

impl Object for TerrainDecalObject {
    // Answers the decal interface ID with this object. Other IDs are answered by the base occupant.
    framework::interfaces! { TerrainDecalObject {
        dyn av_iface::PropOccupantTerrainDecalInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.decal.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.decal.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the decal's reference count.
            framework::refcount::Op::AddRef => self.decal.add_ref(),
            // Releases a reference through the decal's reference count.
            framework::refcount::Op::Release => self.decal.release(),
            framework::refcount::Op::Get => self.prop().occ.ref_count(),
        }
    }
}

/// The `PropOccupantTerrainDecalInterface` face.
impl av_iface::PropOccupantTerrainDecalInterface for TerrainDecalObject {
    framework::delegate! { to self.decal;
        /// Sets the decal texture key and size.
        fn set_decal_texture(&self, key: &PersistResourceKey, decal_texture_size: f32);
        /// Sets the decal's opacity.
        fn set_opacity(&self, opacity: f32);
        /// Sets the decal's size.
        fn set_decal_size(&self, decal_size: f32);
    }
    framework::delegate! { to self.decal, hooks self;
        /// Starts a fade of the opacity from `a1` to `a2` over `a3`, with the given completion action.
        fn set_opacity_fade(&self, start_opacity: f32, from_opacity: PropOccupantTerrainDecalCompletionAction, to_opacity: f32, fade_time: f32);
    }
}

/// The `PropOccupantInterface` face: the base prop occupant's methods.
impl av_iface::PropOccupantInterface for TerrainDecalObject {
    framework::delegate! { to self.prop();
        fn set_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3]);
    }
    framework::delegate! { to self.prop(), hooks self;
        fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    }
    fn get_prop_placement_properties(&self) -> Option<Rc<av_iface::PropPlacementProperties>> {
        None
    }
    fn set_prop_placement_properties(&self, _a0: Option<&Rc<av_iface::PropPlacementProperties>>) {}
    framework::delegate! { to self.prop();
        fn get_prop_type(&self) -> u32;
        fn set_prop_type(&self, prop_type: u32);
        fn get_orientation(&self) -> u32;
        fn set_orientation(&self, orientation: i32) -> bool;
        fn get_state(&self) -> u32;
        fn get_time_of_day_range(&self, out_start_time: &mut f32, out_end_time: &mut f32);
        fn set_random_chance(&self, random_chance: u8);
        fn get_random_chance(&self) -> u32;
        fn get_prop_timer_bitfield(&self) -> u32;
        fn get_prop_timer_state(&self, timer_mask: PropOccupantPropTimerMask) -> bool;
        fn get_prop_usage(&self) -> u32;
        fn set_prop_usage(&self, prop_usage: u8);
    }
    framework::delegate! { to self.prop(), hooks self;
        fn set_state(&self, state: u32);
        fn set_time_of_day_range(&self, start_time: f32, end_time: f32);
        fn set_simulator_date_range(&self, start_date: u32, duration: u32, start_month: u8, start_day: u8);
        fn tick_simulator_date(&self, date: &dyn DateInterface);
        fn set_prop_timer_state(&self, timer_mask: PropOccupantPropTimerMask, timer_state: bool);
    }
}

/// The `Serializable` face.
impl Serializable for TerrainDecalObject {
    framework::delegate! { to self.decal;
        /// Reads the decal's data from the input stream; returns whether it succeeded.
        fn read(&self, s: &dyn IStream) -> bool;
        /// The class ID of the terrain decal prop occupant.
        fn get_gzclsid(&self) -> u32;
    }
    framework::delegate! { to self.decal, hooks self;
        /// Writes the decal's data to the output stream; returns whether it succeeded.
        fn write(&self, s: &dyn OStream) -> bool;
    }
}

/// The `OccupantInterface` face: the decal's Init, Shutdown, `SetPosition` and `SetAllFlags`,
/// the base prop occupant's `GetPosition`, `GetBoundingBox` and Get/SetLotTag, the rest the base
/// occupant's.
impl OccupantInterface for TerrainDecalObject {
    fn as_prop_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PropOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PropOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.decal, hooks self;
        /// Initializes the decal; returns whether it succeeded.
        fn init(&self) -> bool;
        /// Shuts the decal down; returns whether it succeeded.
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.prop().occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.prop().get_position(out_position);
    }
    /// Moves the decal's centre.
    fn set_position(&self, vector: &[f32; 3]) {
        self.decal.set_position(vector);
    }
    fn get_bounding_box(&self, out_corner_min: &mut [f32; 3], out_corner_max: &mut [f32; 3]) {
        self.prop().get_bounding_box(out_corner_min, out_corner_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
        self.prop().occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.prop().occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove_arg: i32) -> bool;
    }
    fn post_occupant_message(&self, message_kind: u32, message_arg: u32) {
        self.prop().occ.post_occupant_message(self, message_kind, message_arg);
    }
    fn get_highlight(&self) -> i32 {
        self.prop().occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.prop().occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, show: bool, show_flag: bool) {
        self.prop().occ.set_visibility(self, show, show_flag);
    }
    framework::delegate! { to self.prop().occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    fn is_occupant_group(&self, occupant_group: u32) -> bool {
        self.prop().occ.is_occupant_group(self, occupant_group)
    }
    fn add_occupant_group(&self, value: u32) {
        self.prop().occ.add_occupant_group(self, value);
    }
    fn get_occupant_groups(&self, out_values: &mut std::collections::BTreeSet<u32>) -> bool {
        self.prop().occ.get_occupant_groups(self, out_values)
    }
    framework::delegate! { to self.prop().occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]);
    }
    framework::delegate! { to self.prop();
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.prop().occ.set_flag(self, flag_bits);
    }
    /// Applies the flag word to the decal.
    fn set_all_flags(&self, all_flags: u32) {
        self.decal.set_all_flags(all_flags);
    }
    fn clear_flag(&self, value: u32) {
        self.prop().occ.clear_flag(self, value);
    }
    framework::delegate! { to self.prop().occ;
        fn is_flag_set(&self, flag_set: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

// ---- PropOccupantVisualEffect (first half) --------------------------------------------------

/// The effect name property Init and `RestartEffect` read (`-914225992`); the next ones (up to
/// 0xc98204c7) are the names per state.
pub const PROP_VISUAL_EFFECT_NAME: u32 = 0xc982_04b8;
/// The effect id property (`711847816`); the next ones (up to 0x2a6def97) are the ids per state.
pub const PROP_VISUAL_EFFECT_ID: u32 = 0x2a6d_ef88;
/// The group CreateVisualEffect(unsigned, unsigned, ..) takes with the id (`-1435636635`).
pub const VISUAL_EFFECT_GROUP: u32 = 0xaa6d_ec65;

/// Visual effect prop occupant, 0xe8 bytes. Only the fields used here are listed. Its constructor is [`Self::new`]. Its destructor frees the name buffer, releases the effect, and drops the base occupant's fields.
pub struct PropOccupantVisualEffect {
    /// The base `PropOccupant`.
    pub prop: PropOccupant,
    /// The effect.
    pub effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The effect name (a string).
    pub name: RefCell<EngineString>,
    /// The effect id.
    pub effect_id: Cell<u32>,
    /// How many name properties (one per state) the exemplar has.
    pub name_count: Cell<u8>,
    /// How many id properties.
    pub id_count: Cell<u8>,
    /// Zero in the constructor; the other half's.
    pub byte_e1: Cell<u8>,
    /// Start the effect after a restart (set when a restart finds nothing to show).
    pub start_pending: Cell<u8>,
    /// 1 in the constructor; saved and loaded.
    pub enabled: Cell<u8>,
}

impl Default for PropOccupantVisualEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl PropOccupantVisualEffect {
    /// Starts from the base occupant with no effect, an empty name, id and counts 0, and a flag byte set to 1.
    pub fn new() -> Self {
        Self {
            prop: PropOccupant::new(),
            effect: RefCell::new(None),
            name: RefCell::new(EngineString::new()),
            effect_id: Cell::new(0),
            name_count: Cell::new(0),
            id_count: Cell::new(0),
            byte_e1: Cell::new(0),
            start_pending: Cell::new(0),
            enabled: Cell::new(1),
        }
    }

    fn effect(&self) -> Option<Rc<dyn VisualEffectInterface>> {
        self.effect.borrow().clone()
    }

    /// Adds a reference, delegating to the base occupant's reference count.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Releases a reference, delegating to the base occupant's reference count.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// With an effect, builds a transform with the prop's position as its translation and the orientation's rotation about y (`sincosf(-o * pi/2)`, computed in f32), then sets it as the effect transform. Returns 0.
    pub fn update_visual_effect_transform(&self, this: &dyn PropSubclassVirtuals) -> u32 {
        let Some(fx) = self.effect() else { return 0 };
        let mut pos = [0.0f32; 3];
        this.get_position(&mut pos);
        let o = this.get_orientation().cast_signed();
        let a = (-o).to_f32_lossy() * 1.570_796_4_f32;
        // Computes sine and cosine with the x86_64 libm `sincosf`.
        let (s, c) = framework::x86_libm::sincosf(a);
        let sin_scaled = s * 0.0;
        let neg_cos = -(c * 0.0);
        let sum_term = sin_scaled + 0.0;
        let prod_term = sin_scaled * 0.0;
        let one_minus = 1.0 - prod_term;
        let neg_sin = 0.0 - s;
        let t = Transform {
            // Flags are ORed with 5 (rotation and translation), and generation is bumped twice (0 +
            // 2).
            generation: 2,
            flags: 5,
            rot: av_iface::Matrix3 {
                rows: [
                    Vector3::new(c, neg_cos, s),
                    Vector3::new(sum_term, one_minus, neg_cos),
                    Vector3::new(neg_sin, sum_term, c),
                ],
            },
            trans_scale: [pos[0], pos[1], pos[2], 1.0],
        };
        fx.set_effect_transform(&t);
        0
    }

    /// Stops and drops the current effect, then creates a new one. With per-state names, it uses the name of the current state (none past the last state, "off" when there is no state). With per-state ids, it creates the effect from the current state's id. Otherwise it uses the name or the id.
    /// A created effect gets its transform and, if the start-requested flag was set on entry, is started with `StartEffect(true)`. If nothing was created, the flag is set to 1.
    /// The return value is a by-product of the lookups (the counts, a property lookup or the name's first byte). An empty name returns false.
    pub fn restart_effect(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let pending = self.start_pending.get();
        if self.effect.borrow().is_some() {
            this.stop_effect(true);
            *self.effect.borrow_mut() = None;
        }
        let em = || ctx().effects_manager();
        let state = self.prop.state.get();

        let created: bool = if self.name_count.get() == 0 {
            let mut found: bool;
            if self.id_count.get() == 0 {
                let name = EngineString::from_str(self.name.borrow().as_str());
                if !name.as_str().is_empty() {
                    *self.effect.borrow_mut() = None;
                    let mut out = None;
                    let ok = em().create_visual_effect_by_name(name.as_str(), &mut out);
                    *self.effect.borrow_mut() = out;
                    if !ok {
                        self.start_pending.set(1);
                        return false;
                    }
                    return self.restart_effect_finish(this, pending, this);
                }
                found = false;
            } else {
                if state >= self.id_count.get() {
                    self.start_pending.set(1);
                    return true;
                }
                let holder =
                    this.occupant().as_property_holder().expect("AsPropertyHolder: a null call in the original");
                let mut id = self.effect_id.get();
                found = prop_value_u32(&*holder, PROP_VISUAL_EFFECT_ID.wrapping_add(u32::from(state)), &mut id);
                self.effect_id.set(id);
            }
            let id = self.effect_id.get();
            if id == 0 {
                self.start_pending.set(1);
                return found;
            }
            *self.effect.borrow_mut() = None;
            let mut out = None;
            found = em().create_visual_effect_by_ids(VISUAL_EFFECT_GROUP, id, &mut out);
            *self.effect.borrow_mut() = out;
            found
        } else if self.name_count.get() > state {
            let holder = this.occupant().as_property_holder().expect("AsPropertyHolder: a null call in the original");
            {
                let mut n = self.name.borrow_mut();
                prop_value_string(&*holder, PROP_VISUAL_EFFECT_NAME.wrapping_add(u32::from(state)), &mut n);
            }
            let name = EngineString::from_str(self.name.borrow().as_str());
            if name.as_str().is_empty() {
                self.start_pending.set(1);
                return false;
            }
            if name.as_str() == "off" {
                self.start_pending.set(1);
                return false;
            }
            *self.effect.borrow_mut() = None;
            let mut out = None;
            let ok = em().create_visual_effect_by_name(name.as_str(), &mut out);
            *self.effect.borrow_mut() = out;
            ok
        } else {
            self.start_pending.set(1);
            return true;
        };
        if !created {
            self.start_pending.set(1);
            return false;
        }
        self.restart_effect_finish(this, pending, this)
    }

    /// Tail of `restart_effect`: sets the transform, then starts the effect with `start_effect(true)` if the start-requested flag was set on entry. Returns the transform's 0.
    fn restart_effect_finish(
        &self,
        this: &dyn PropSubclassVirtuals,
        pending: u8,
        vt: &dyn PropSubclassVirtuals,
    ) -> bool {
        let r = self.update_visual_effect_transform(this).trunc::<u8>() != 0;
        if pending == 0 {
            return r;
        }
        vt.start_effect(true);
        false
    }

    /// If already initialized, returns true. Otherwise reads the box from the size property (exactly three floats, otherwise 16 on each axis) at the position. Reads the name property (and how many per-state names follow, up to 16), or else the id property (and its per-state ids). Either sets the start-requested flag.
    /// Runs the base occupant init and restarts the effect when there is a name or an id. Returns true.
    pub fn init(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if occ.is_initialized() {
            return true;
        }
        let holder = occ.as_property_holder().expect("AsPropertyHolder: a null call in the original");
        let mut v = Vec::new();
        let size = if prop_value_vec_f32(&*holder, PROP_OCCUPANT_SIZE, &mut v) && v.len() == 3 {
            [v[0], v[1], v[2]]
        } else {
            [DEFAULT_OCCUPANT_SIZE; 3]
        };
        set_box_from_size(&self.prop, this, size);
        self.name_count.set(0);
        self.id_count.set(0);
        let got_name = {
            let mut n = self.name.borrow_mut();
            prop_value_string(&*holder, PROP_VISUAL_EFFECT_NAME, &mut n)
        };
        if got_name {
            self.name_count.set(1);
            let mut p = PROP_VISUAL_EFFECT_NAME + 1;
            loop {
                if !holder.has_property(p) {
                    break;
                }
                p += 1;
                self.name_count.set(self.name_count.get().wrapping_add(1));
                if p >= PROP_VISUAL_EFFECT_NAME + 16 {
                    break;
                }
            }
            self.start_pending.set(1);
        } else {
            let mut id = self.effect_id.get();
            let got = prop_value_u32(&*holder, PROP_VISUAL_EFFECT_ID, &mut id);
            self.effect_id.set(id);
            if got {
                self.id_count.set(1);
                let mut p = PROP_VISUAL_EFFECT_ID + 1;
                while p < PROP_VISUAL_EFFECT_ID + 16 {
                    if !holder.has_property(p) {
                        break;
                    }
                    p += 1;
                    self.id_count.set(self.id_count.get().wrapping_add(1));
                }
                self.start_pending.set(1);
            }
        }
        if !occ.is_initialized() {
            self.prop.occ.init(&*occ);
        }
        if !self.name.borrow().as_str().is_empty() || self.effect_id.get() != 0 {
            self.restart_effect(this);
        }
        true
    }

    /// If not initialized, returns true. Otherwise stops and drops the effect, runs the base prop-occupant shutdown, and returns true.
    pub fn shutdown(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if !occ.is_initialized() {
            return true;
        }
        if let Some(fx) = self.effect() {
            fx.stop(VisualEffectTransitionType(0));
            *self.effect.borrow_mut() = None;
        }
        self.prop.shutdown(&*occ);
        true
    }

    /// Writes version 3, then the base prop-occupant data, the two flags, and the name and id. When the effect uses per-state names or ids, writes an empty name and 0 instead. Returns true if the stream reports no error.
    pub fn write(&self, this: &dyn PropSubclassVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let occ = this.occupant();
        if self.prop.write(&*occ, s) {
            s.set_uint8(self.start_pending.get());
            s.set_uint8(self.enabled.get());
            if self.name_count.get() == 0 && self.id_count.get() == 0 {
                s.set_gz_str(&self.name.borrow());
                s.set_uint32(self.effect_id.get());
            } else {
                s.set_gz_str(&EngineString::new());
                s.set_uint32(0);
            }
        }
        !s.get_error()
    }

    /// Accepts only version 3, otherwise returns false. Reads the base prop-occupant data and, if that succeeds, the same fields that `write` writes. Returns true if the stream reports no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return false;
        }
        if self.prop.read(s) {
            for cell in [&self.start_pending, &self.enabled] {
                let mut b = cell.get();
                s.get_uint8(&mut b);
                cell.set(b);
            }
            s.get_gz_str(&mut self.name.borrow_mut());
            let mut id = self.effect_id.get();
            s.get_uint32(&mut id);
            self.effect_id.set(id);
        }
        !s.get_error()
    }
}

// ---- PropOccupantVisualEffect (second half, sheet R-O0-05b) ---------------------------------

/// Also the first interface ID that `query_interface` accepts.
pub const CLSID_PROP_OCCUPANT_VISUAL_EFFECT: u32 = 0x2977_aa49;

impl PropOccupantVisualEffect {
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PROP_OCCUPANT_VISUAL_EFFECT
    }

    /// Returns the object's occupant interface.
    pub fn as_occupant(&self, this: &dyn PropSubclassVirtuals) -> Rc<dyn OccupantInterface> {
        this.occupant()
    }

    /// Returns the embedded prop occupant.
    pub fn as_prop_occupant(&self) -> &PropOccupant {
        &self.prop
    }

    /// Sets the position on the base prop occupant, then updates the effect transform. The update's 0 is the result.
    pub fn set_position(&self, this: &dyn PropSubclassVirtuals, p: &[f32; 3]) -> u32 {
        self.prop.set_position(p);
        self.update_visual_effect_transform(this)
    }

    /// Clamps the orientation to 0..=3 and stores it, then updates the effect transform. Returns true.
    pub fn set_orientation(&self, this: &dyn PropSubclassVirtuals, o: i32) -> bool {
        let v = o.max(0);
        self.prop.orientation.set(if v >= 3 { 3 } else { v.trunc::<u8>() });
        self.update_visual_effect_transform(this);
        true
    }

    /// With an effect, and when the start-requested flag is set and flag bit 1 changes: if the bit is cleared, the effect is stopped in the renderer (argument 1). If it is set, the effect is started (argument chosen by the second flag), and that second flag is cleared.
    /// Then applies the flags to the base occupant.
    pub fn set_all_flags(&self, f: u32) {
        let b = f.trunc::<u8>();
        if let Some(fx) = self.effect()
            && self.start_pending.get() != 0
            && (self.prop.occ.get_flags().trunc::<u8>() ^ b) & 2 != 0
        {
            if b & 2 == 0 {
                fx.stop(VisualEffectTransitionType(1));
            } else {
                let t = u32::from(self.enabled.get() == 0);
                fx.start(VisualEffectTransitionType(t));
                self.enabled.set(0);
            }
        }
        self.prop.occ.set_all_flags(f);
    }

    /// If the new state differs from the stored byte (compared against the full argument), stores it as a byte and restarts the effect.
    pub fn set_state(&self, this: &dyn PropSubclassVirtuals, s: u32) {
        if u32::from(self.prop.state.get()) == s {
            return;
        }
        self.prop.state.set(s.trunc::<u8>());
        self.restart_effect(this);
    }

    /// If the name equals the current one, returns false. Otherwise clears the id, stores the name, zeroes the name and id counts and the byte after them, and returns the result of restarting the effect.
    pub fn set_effect_type_name(&self, this: &dyn PropSubclassVirtuals, name: &str) -> bool {
        if self.name.borrow().as_str() == name {
            return false;
        }
        self.effect_id.set(0);
        *self.name.borrow_mut() = EngineString::from_str(name);
        self.clear_counts();
        self.restart_effect(this)
    }

    /// Setting a new id clears the name, stores the id, zeroes the name and id counts, and restarts the effect, returning its result (tail call).
    /// When the id is unchanged, returns false.
    pub fn set_effect_type_id(&self, this: &dyn PropSubclassVirtuals, id: u32) -> bool {
        if self.effect_id.get() == id {
            return false;
        }
        *self.name.borrow_mut() = EngineString::new();
        self.effect_id.set(id);
        self.clear_counts();
        self.restart_effect(this)
    }

    /// Both effect-type setters clear the name count, the id count and `fe1` in one write;
    /// the bytes between them are padding.
    fn clear_counts(&self) {
        self.name_count.set(0);
        self.id_count.set(0);
        self.byte_e1.set(0);
    }

    /// Without an effect, returns false, and sets the start-requested flag if it was clear. With an effect, starts it in the renderer (flag bit 1) with `!b`, sets the start-requested flag, and returns true.
    pub fn start_effect(&self, b: bool) -> bool {
        let r = match self.effect() {
            None => {
                if self.start_pending.get() != 0 {
                    return false;
                }
                false
            }
            Some(fx) => {
                if self.prop.occ.get_flags() & 2 != 0 {
                    fx.start(VisualEffectTransitionType(u32::from(b) ^ 1));
                }
                true
            }
        };
        self.start_pending.set(1);
        r
    }

    /// Returns false if there is no effect or the start-requested flag is clear. Otherwise stops the effect in the renderer with `!b`, clears the start-requested flag, and returns true.
    pub fn stop_effect(&self, b: bool) -> bool {
        let Some(fx) = self.effect() else { return false };
        if self.start_pending.get() == 0 {
            return false;
        }
        if self.prop.occ.get_flags() & 2 != 0 {
            fx.stop(VisualEffectTransitionType(u32::from(b) ^ 1));
        }
        self.start_pending.set(0);
        true
    }
}

// ---- PropOccupantBurntBuilding -------------------------------------------------------------

/// Class ID of the burnt building prop occupant.
pub const CLSID_PROP_OCCUPANT_BURNT_BUILDING: u32 = 0xc9ef_b016;
/// Key under which `init` requests the five burnt-building textures from the texture binding factory. The same key is requested for all five.
pub const BURNT_TEXTURE_KEY: [u32; 3] = [0x7ab5_0e44, 0x1abe_787d, 0xa9f0_e710];
/// Texture scale of the projected burn (`k_one * 0.0625f`, Rebuild and Draw).
const BURNT_TEX_SCALE: f32 = 0.0625;

/// What Draw calls on `DrawContext` (App): the zoom and the methods, in the order Draw
/// calls them.
/// `EnableBlendStateFlag`, `SetTexTransform4`, `SetModelShade` and `SetDefaultRenderState` are still
/// pending in `App`.
pub trait BurntDrawContext {
    fn zoom(&self) -> i32;
    fn reset_model_view_transform(&self);
    fn set_render_state(&self, s: &PackedRenderStateBits);
    fn set_model_shade(&self, inst: Option<&Rc<dyn ModelInstanceInterface>>, shade: &[f32; 3]);
    fn set_texture(&self, id: u32, stage: u32);
    /// SetTexWrapModes(eGDTextureParam, eGDTextureParam, int).
    fn set_tex_wrap_modes(&self, s: u32, t: u32, stage: i32);
    fn enable_blend_state_flag(&self, f: u32);
    fn set_depth_offset(&self, d: i32);
    fn set_tex_transform4(&self, m: &[[f32; 4]; 4], stage: u32);
    /// DrawPrims(eGDPrimType, eGDVertexFormat, unsigned, void const*).
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[f32]);
    fn clear_tex_transform(&self, stage: u32);
    fn reset_shade(&self);
    fn set_default_render_state(&self);
}

/// A burnt building prop occupant.
/// Its construction is [`Self::new`]. Dropping it frees the texture vector and the base model and occupant parts, including the vertex block even when `shutdown` did not run.
pub struct PropOccupantBurntBuilding {
    /// The base `PropOccupant`.
    pub prop: PropOccupant,
    /// The model shade inside the basic model-instance subobject, the other sheet's
    /// state; `SetModelShade` reads it.
    pub shade: Cell<[f32; 3]>,
    /// A list of texture bindings, one per zoom.
    pub textures: RefCell<Vec<Option<Rc<TextureBindingRef>>>>,
    /// The box saved and loaded (`SetBoundsFromOccupant`).
    pub saved_box: Cell<[f32; 6]>,
    /// Four vertices of five floats, 80 bytes in all.
    pub vertices: RefCell<Option<Box<[f32; 20]>>>,
    /// The packed render state.
    pub render_state: Cell<PackedRenderStateBits>,
    /// The box minimum times 1/16 (the texture origin).
    pub tex_origin: Cell<[f32; 3]>,
}

impl Default for PropOccupantBurntBuilding {
    fn default() -> Self {
        Self::new()
    }
}

impl PropOccupantBurntBuilding {
    /// Starts with no textures and no vertices, the saved box set to (0, 1, 1)-(0, 0, 0), render state 0 and the texture origin at zero.
    pub fn new() -> Self {
        Self {
            prop: PropOccupant::new(),
            shade: Cell::new([0.0; 3]),
            textures: RefCell::new(Vec::new()),
            saved_box: Cell::new([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
            vertices: RefCell::new(None),
            render_state: Cell::new(PackedRenderStateBits::default()),
            tex_origin: Cell::new([0.0; 3]),
        }
    }

    /// Adds a reference through the base occupant.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Releases a reference through the base occupant.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// Class ID of the burnt building prop occupant.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PROP_OCCUPANT_BURNT_BUILDING
    }

    /// Returns the occupant interface of this object.
    pub fn get_owner(&self, this: &dyn PropSubclassVirtuals) -> Rc<dyn OccupantInterface> {
        this.occupant()
    }

    /// Ignores the owner; does nothing.
    pub fn set_owner(&self, _owner: Option<&Rc<dyn Object>>) {}

    /// Rebuilds the quad over the top of the box, at min y + 0.1. Corners are (min.x, min.z), (max.x, min.z), (max.x, max.z) and (min.x, max.z); the last two floats of each vertex are left untouched.
    /// Sets the texture origin to `min * (1/16)`.
    /// The untouched floats are zero here.
    pub fn rebuild(&self) {
        let lo = self.prop.bbox_min.get();
        let hi = self.prop.bbox_max.get();
        let mut vb = self.vertices.borrow_mut();
        let v = vb.get_or_insert_with(|| Box::new([0.0; 20]));
        v[1] = lo[1] + 0.1;
        for k in 0..3 {
            v[6 + 5 * k] = lo[1] + 0.1;
        }
        v[0] = lo[0];
        v[2] = lo[2];
        v[5] = hi[0];
        v[7] = lo[2];
        v[10] = hi[0];
        v[12] = hi[2];
        v[15] = lo[0];
        v[17] = hi[2];
        let k = 1.0f32 * BURNT_TEX_SCALE;
        self.tex_origin.set([lo[0] * k, lo[1] * k, k * lo[2]]);
    }

    /// If already initialized, returns true. Otherwise runs the base occupant init. If the texture list is empty, fills it with five entries, each the factory's binding of [`BURNT_TEXTURE_KEY`].
    /// Sets the packed render state. If the occupant is loaded (flag bit 1), rebuilds the quad. Returns true.
    pub fn init(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if occ.is_initialized() {
            return true;
        }
        self.prop.occ.init(&*occ);
        if self.textures.borrow().is_empty() {
            self.textures.borrow_mut().resize(5, None);
            // SysServPtr<TextureBindingFactoryInterface, 0xfac0e219, 0x1ac0e11a>: the service
            // SL::spTextureBindingFactory holds.
            let f = ctx().texture_binding_factory();
            let [type_id, group_id, instance_id] = BURNT_TEXTURE_KEY;
            let key = PersistResourceKey { type_id, group_id, instance_id };
            for i in 0..5 {
                let b = f.get_binding_by_key(&key);
                self.textures.borrow_mut()[i] = b;
            }
        }
        let mut rs = self.render_state.get();
        rs.pack_render_state(true, true, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
        self.render_state.set(rs);
        if self.prop.occ.state_byte() & 2 == 0 {
            return true;
        }
        self.rebuild();
        true
    }

    /// If not initialized, returns true. Otherwise runs the base occupant shutdown (not the prop's own), releases the five texture bindings, empties the list, frees the vertices, and returns true.
    pub fn shutdown(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if !occ.is_initialized() {
            return true;
        }
        self.prop.occ.shutdown(&*occ);
        self.textures.borrow_mut().clear();
        *self.vertices.borrow_mut() = None;
        true
    }

    /// Writes version 3, the base prop-occupant data and the saved box. Returns true if the stream reports no error.
    pub fn write(&self, this: &dyn PropSubclassVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let occ = this.occupant();
        if self.prop.write(&*occ, s) {
            let b = self.saved_box.get();
            let bb = BoundingBox { min: Vector3::new(b[0], b[1], b[2]), max: Vector3::new(b[3], b[4], b[5]) };
            crate::load_save_help::write_s3d_bounding_box(s, &bb);
        }
        !s.get_error()
    }

    /// Accepts only version 3, otherwise returns false. Reads the base prop-occupant data and the saved box (six 32-bit floats). Returns true if the stream reports no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return false;
        }
        if self.prop.read(s) {
            let mut b = self.saved_box.get();
            for f in &mut b {
                s.get_float32(f);
            }
            self.saved_box.set(b);
        }
        !s.get_error()
    }

    /// When flag bit 1 changes, the model instance is added to the renderer if it is not there, or removed if it is. Then applies the flags to the base occupant.
    pub fn set_all_flags(&self, this: &dyn PropSubclassVirtuals, f: u32) {
        if (self.prop.occ.get_flags().trunc::<u8>() ^ f.trunc::<u8>()) & 2 != 0 {
            let r = ctx().renderer();
            let inst = this.model_instance();
            let inserted = r.is_model_inserted(inst.as_ref());
            if f & 2 == 0 {
                if inserted {
                    r.remove_model(inst.as_ref());
                }
            } else if !inserted {
                r.insert_model(inst.as_ref());
            }
        }
        self.prop.occ.set_all_flags(f);
    }

    /// Copies the occupant's box to both the current box and the saved box, then rebuilds the quad.
    pub fn set_bounds_from_occupant(&self, o: &dyn OccupantInterface) {
        let (mut lo, mut hi) = (self.prop.bbox_min.get(), self.prop.bbox_max.get());
        o.get_bounding_box(&mut lo, &mut hi);
        self.prop.bbox_min.set(lo);
        self.prop.bbox_max.set(hi);
        self.saved_box.set([lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]]);
        self.rebuild();
    }

    /// Returns the box.
    pub fn get_world_bounds(&self, out: &mut BoundingBox) {
        let (lo, hi) = (self.prop.bbox_min.get(), self.prop.bbox_max.get());
        out.min = Vector3::new(lo[0], lo[1], lo[2]);
        out.max = Vector3::new(hi[0], hi[1], hi[2]);
    }

    /// Writes the id of the first texture, or 0 when there is none.
    pub fn get_sort_value(&self, out: &mut u32) {
        let t = self.textures.borrow();
        *out = match t.first() {
            Some(Some(b)) => crate::lot_retaining_wall_model::binding_first_id(b),
            _ => 0,
        };
    }

    /// Skipped when `skip` is set, or when there are no vertices or no texture for the current zoom.
    /// Otherwise draws the quad with the zoom's texture, clamped, with blending off and depth offset 5. The texture transform has scale (1/16, -1/16, 1/16) and the texture origin projected to view coordinates as translation `(-x/16, y/16, -z/16)`. Then restores the render state and returns true.
    pub fn draw(&self, this: &dyn PropSubclassVirtuals, dc: &dyn BurntDrawContext, skip: bool) -> bool {
        let vb = self.vertices.borrow();
        let Some(verts) = vb.as_ref().filter(|_| !skip) else { return true };
        let tex = self.textures.borrow();
        // The zoom is read twice, as in the original.
        if !matches!(tex.get(dc.zoom().wrap::<usize>()), Some(Some(_))) {
            return true;
        }
        dc.reset_model_view_transform();
        dc.set_render_state(&self.render_state.get());
        dc.set_model_shade(this.model_instance().as_ref(), &self.shade.get());
        let b = tex[dc.zoom().wrap::<usize>()].clone().expect("texture checked above");
        dc.set_texture(crate::lot_retaining_wall_model::binding_first_id(&b), 0);
        dc.set_tex_wrap_modes(3, 3, 0);
        dc.enable_blend_state_flag(0);
        dc.set_depth_offset(5);
        let mut m = [[0.0f32; 4]; 4];
        for (i, row) in m.iter_mut().enumerate() {
            row[i] = 1.0;
        }
        let mut p = self.tex_origin.get();
        ctx().view_utility_statics().project_point_to_view_coordinates(&mut p);
        m[0][0] = 0.0625;
        m[1][1] = -0.0625;
        m[2][2] = 0.0625;
        m[3][0] = p[0] * -0.0625;
        m[3][1] = p[1] * 0.0625;
        m[3][2] = -0.0625 * p[2];
        dc.set_tex_transform4(&m, 0);
        dc.draw_prims(6, 2, 4, &verts[..]);
        dc.clear_tex_transform(0);
        dc.reset_shade();
        dc.set_default_render_state();
        dc.set_depth_offset(0);
        true
    }
}

/// The burnt building as a COM object. It embeds the prop occupant and the model-instance base. It answers owner get/set, world bounds, sort value and draw itself, as the burnt building does.
pub struct BurntBuildingObject {
    me: Weak<BurntBuildingObject>,
    pub burnt: PropOccupantBurntBuilding,
    /// The model-instance subobject.
    pub basic: av_scene3d::model::ModelInstanceBasic,
}

impl BurntBuildingObject {
    /// Constructed behind an `Rc`, which owns the allocation. The object passes itself as the hooks.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            burnt: PropOccupantBurntBuilding::new(),
            basic: av_scene3d::model::ModelInstanceBasic::new(),
        })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PropOccupantBurntBuilding outside its Rc")
    }

    fn prop(&self) -> &PropOccupant {
        &self.burnt.prop
    }
}

impl PropSubclassVirtuals for BurntBuildingObject {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn message_target(&self) -> Option<TargetRef> {
        Some(self.me() as TargetRef)
    }
    fn add_ref(&self) -> u32 {
        self.burnt.add_ref()
    }
    fn release(&self) -> u32 {
        self.burnt.release()
    }
    framework::delegate! { to self.prop();
        fn get_position(&self, p: &mut [f32; 3]);
        fn set_position(&self, p: &[f32; 3]);
        fn get_orientation(&self) -> u32;
    }
    fn shutdown(&self) -> bool {
        self.burnt.shutdown(self)
    }
    fn start_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantBurntBuilding has no StartEffect")
    }
    fn stop_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantBurntBuilding has no StopEffect")
    }
    fn activate_controller(&self, _b: bool) {
        unreachable!("cSC4PropOccupantBurntBuilding has no ActivateController")
    }
    /// Model instance view of this object, reached through the `basic` field.
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        Some(self.me() as Rc<dyn ModelInstanceInterface>)
    }
}

impl PropOccupantVirtuals for BurntBuildingObject {
    framework::delegate! { to self.prop().occ;
        fn is_initialized(&self) -> bool;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
    }
    fn has_property(&self, id: u32) -> bool {
        PropertyHolderInterface::has_property(&**self.prop().occ.holder(), id)
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me() as Rc<dyn OccupantInterface>)
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.prop();
        fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool;
    }
    framework::delegate! { to self.prop(), hooks self;
        fn set_state(&self, state: u32);
        fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool);
    }
}

impl framework::message2::MessageTarget2Interface for BurntBuildingObject {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Message handling is inherited from the base prop occupant and is not overridden here.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.prop().do_message(self, &**msg)
    }
}

impl Object for BurntBuildingObject {
    // Queries the burnt building's COM interfaces.
    framework::interfaces! { BurntBuildingObject {
        id CLSID_PROP_OCCUPANT_BURNT_BUILDING => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.burnt.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.burnt.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the burnt building's reference count.
            framework::refcount::Op::AddRef => self.burnt.add_ref(),
            // Releases a reference through the burnt building's reference count.
            framework::refcount::Op::Release => self.burnt.release(),
            framework::refcount::Op::Get => self.prop().occ.ref_count(),
        }
    }
}

/// The `PropOccupantInterface` face, the primary interface: the `PropOccupant` methods.
impl av_iface::PropOccupantInterface for BurntBuildingObject {
    framework::delegate! { to self.prop();
        fn set_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3]);
    }
    framework::delegate! { to self.prop(), hooks self;
        fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    }
    fn get_prop_placement_properties(&self) -> Option<Rc<av_iface::PropPlacementProperties>> {
        None
    }
    fn set_prop_placement_properties(&self, _a0: Option<&Rc<av_iface::PropPlacementProperties>>) {}
    framework::delegate! { to self.prop();
        fn get_prop_type(&self) -> u32;
        fn set_prop_type(&self, prop_type: u32);
        fn get_orientation(&self) -> u32;
        fn set_orientation(&self, orientation: i32) -> bool;
        fn get_state(&self) -> u32;
        fn get_time_of_day_range(&self, out_start: &mut f32, out_end: &mut f32);
        fn set_random_chance(&self, random_chance: u8);
        fn get_random_chance(&self) -> u32;
        fn get_prop_timer_bitfield(&self) -> u32;
        fn get_prop_timer_state(&self, prop_timer_mask: PropOccupantPropTimerMask) -> bool;
        fn get_prop_usage(&self) -> u32;
        fn set_prop_usage(&self, prop_usage: u8);
    }
    framework::delegate! { to self.prop(), hooks self;
        fn set_state(&self, state: u32);
        fn set_time_of_day_range(&self, start: f32, end: f32);
        fn set_simulator_date_range(&self, start_date: u32, duration: u32, month: u8, day: u8);
        fn tick_simulator_date(&self, date: &dyn DateInterface);
        fn set_prop_timer_state(&self, prop_timer_mask: PropOccupantPropTimerMask, prop_timer_state: bool);
    }
}

/// The `Serializable` face.
impl Serializable for BurntBuildingObject {
    framework::delegate! { to self.burnt;
        /// Reads the burnt building's state from a stream.
        fn read(&self, s: &dyn IStream) -> bool;
        /// Returns the burnt building's class ID.
        fn get_gzclsid(&self) -> u32;
    }
    framework::delegate! { to self.burnt, hooks self;
        /// Writes the burnt building's state to a stream.
        fn write(&self, s: &dyn OStream) -> bool;
    }
}

/// PropOccupant's `GetPosition`, `GetBoundingBox` and Get/SetLotTag, the rest Occupant's.
impl OccupantInterface for BurntBuildingObject {
    fn as_prop_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PropOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PropOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    framework::delegate! { to self.burnt, hooks self;
        /// Initialises the burnt building.
        fn init(&self) -> bool;
        /// Shuts down the burnt building.
        fn shutdown(&self) -> bool;
    }
    framework::delegate! { to self.prop().occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    framework::delegate! { to self.prop();
        fn get_position(&self, out_position: &mut [f32; 3]);
        /// Position setting is inherited from the base prop occupant and is not overridden here.
        fn set_position(&self, vector: &[f32; 3]);
        fn get_bounding_box(&self, out_corner_min: &mut [f32; 3], out_corner_max: &mut [f32; 3]);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
        self.prop().occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.prop().occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, message_kind: u32, message_arg: u32) {
        self.prop().occ.post_occupant_message(self, message_kind, message_arg);
    }
    fn get_highlight(&self) -> i32 {
        self.prop().occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.prop().occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, show: bool, show_flag: bool) {
        self.prop().occ.set_visibility(self, show, show_flag);
    }
    framework::delegate! { to self.prop().occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    fn is_occupant_group(&self, occupant_group: u32) -> bool {
        self.prop().occ.is_occupant_group(self, occupant_group)
    }
    fn add_occupant_group(&self, group: u32) {
        self.prop().occ.add_occupant_group(self, group);
    }
    fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool {
        self.prop().occ.get_occupant_groups(self, out_groups)
    }
    framework::delegate! { to self.prop().occ;
        fn get_occupant_manager_b_box(&self, out_values: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, values: &[u8; 4]);
    }
    framework::delegate! { to self.prop();
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.prop().occ.set_flag(self, flag_bits);
    }
    /// Sets all of the burnt building's flags from a single value.
    fn set_all_flags(&self, all_flags: u32) {
        self.burnt.set_all_flags(self, all_flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.prop().occ.clear_flag(self, flag_bits);
    }
    framework::delegate! { to self.prop().occ;
        fn is_flag_set(&self, flag_index: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

/// The av_scene3d `DrawContext` (the `Rc` Render3D hands out) as [`BurntDrawContext`]: each
/// method is the `DrawContext` function of the same name.
pub struct S3dBurntDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl BurntDrawContext for S3dBurntDraw<'_> {
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    framework::delegate! { to self.0;
        /// Resets the model-view transform to its default.
        fn reset_model_view_transform(&self);
        /// Applies a packed render state to the draw context.
        fn set_render_state(&self, s: &PackedRenderStateBits);
    }
    /// Sets the shade applied to a model instance.
    fn set_model_shade(&self, inst: Option<&Rc<dyn ModelInstanceInterface>>, shade: &[f32; 3]) {
        self.0.set_model_shade(inst, Some(&av_iface::Vector3 { x: shade[0], y: shade[1], z: shade[2] }));
    }
    /// Binds a texture to a stage.
    fn set_texture(&self, id: u32, stage: u32) {
        self.0.set_texture(id.cast_signed(), stage.cast_signed());
    }
    /// Sets the texture wrap modes for a stage.
    fn set_tex_wrap_modes(&self, s: u32, t: u32, stage: i32) {
        self.0.set_tex_wrap_modes(s.cast_signed(), t.cast_signed(), stage);
    }
    /// Enables or disables a blend state flag.
    fn enable_blend_state_flag(&self, f: u32) {
        self.0.enable_blend_state_flag(f != 0);
    }
    /// Sets the depth offset.
    fn set_depth_offset(&self, d: i32) {
        self.0.set_depth_offset(d);
    }
    /// Sets the texture transform matrix for a stage.
    fn set_tex_transform4(&self, m: &[[f32; 4]; 4], stage: u32) {
        self.0.set_tex_transform4(&av_iface::Matrix4 { m: *m }, stage.cast_signed());
    }
    /// Draws primitives of the given type and vertex format from the supplied vertex data.
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[f32]) {
        assert!(count as usize * 5 <= vertices.len());
        // SAFETY: `count` vertices of 5 floats (V3F_T2F) from the occupant's array, alive for the call.
        unsafe { self.0.draw_prims_buffer(prim, format, count, vertices.as_ptr().cast::<u8>()) }
    }
    /// Clears the texture transform for a stage.
    fn clear_tex_transform(&self, stage: u32) {
        self.0.clear_tex_transform(stage.cast_signed());
    }
    framework::delegate! { to self.0;
        /// Resets the shade to its default.
        fn reset_shade(&self);
        /// Restores the default render state.
        fn set_default_render_state(&self);
    }
}

/// The `ModelInstanceInterface` face, reached through the `basic` field.
impl ModelInstanceInterface for BurntBuildingObject {
    /// Returns the owner object.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me()))
    }
    /// Setting the owner is a no-op.
    fn set_owner(&self, _a0: Option<&Rc<dyn Object>>) {}
    framework::delegate! { to self.basic;
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.basic.get_bounds(self, out_bounding_box);
    }
    /// Reports the object's world-space bounding box.
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.burnt.get_world_bounds(out_bounding_box);
    }
    framework::delegate! { to self.basic;
        fn get_transform(&self, out_transform: &mut Transform);
        fn set_transform(&self, transform: &Transform);
    }
    fn pick(&self, _a0: &mut av_iface::PickContext) -> bool {
        self.basic.pick()
    }
    /// Draws the burnt building using the given draw context.
    fn draw(&self, draw_context: &av_iface::DrawContext, use_flag: bool) -> bool {
        self.burnt.draw(self, &S3dBurntDraw(draw_context), use_flag)
    }
    framework::delegate! { to self.basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
        fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords);
    }
    /// Reports the sort value used for draw ordering.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.burnt.get_sort_value(out_sort_value);
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.basic.get_res_model()
    }
}

// ---- PropOccupantAutomataController ---------------------------------------------------------

/// Class ID of the automata controller.
pub const CLSID_PROP_OCCUPANT_AUTOMATA_CONTROLLER: u32 = 0x2a40_17a0;
/// The exemplar name property Init falls back to (`32`).
pub const PROP_EXEMPLAR_NAME: u32 = 0x20;

/// Occupies 0xe0 bytes.
/// Construction is [`Self::new`]. Dropping frees the template buffer, releases the controller and drops the base occupant's fields.
pub struct PropOccupantAutomataController {
    /// Base `PropOccupant` data for this object.
    pub prop: PropOccupant,
    /// The automata that drives this object, if any.
    pub controller: RefCell<Option<Rc<dyn AutomataControllerInterface>>>,
    /// The name of the controller's setup, held as a string.
    pub template: RefCell<EngineString>,
    /// A single-byte flag.
    pub active: Cell<u8>,
}

impl Default for PropOccupantAutomataController {
    fn default() -> Self {
        Self::new()
    }
}

impl PropOccupantAutomataController {
    /// Builds the base occupant with no controller, an empty template, and inactive state.
    pub fn new() -> Self {
        Self {
            prop: PropOccupant::new(),
            controller: RefCell::new(None),
            template: RefCell::new(EngineString::new()),
            active: Cell::new(0),
        }
    }

    fn controller(&self) -> Option<Rc<dyn AutomataControllerInterface>> {
        self.controller.borrow().clone()
    }

    /// Adds a reference through the embedded base occupant's count.
    pub fn add_ref(&self) -> u32 {
        self.prop.occ.add_ref()
    }

    /// Releases a reference through the embedded base occupant's count.
    pub fn release(&self) -> u32 {
        self.prop.occ.release()
    }

    /// Returns the automata controller's class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PROP_OCCUPANT_AUTOMATA_CONTROLLER
    }

    /// Returns the embedded occupant handle.
    pub fn as_occupant(&self, this: &dyn PropSubclassVirtuals) -> Rc<dyn OccupantInterface> {
        this.occupant()
    }

    /// Returns the base prop occupant.
    pub fn as_prop_occupant(&self) -> &PropOccupant {
        &self.prop
    }

    /// Sets the position via the base prop occupant.
    pub fn set_position(&self, p: &[f32; 3]) {
        self.prop.set_position(p);
    }

    /// If already initialised, returns true.
    /// Otherwise sets the bounding box from the size property (16 per axis when absent; the first three floats otherwise) at the position.
    /// The template comes from the controller name property, or the exemplar name if that is absent, and is marked active.
    /// Then runs base occupant initialisation. If the controller is active and the prop is in the renderer, it is activated.
    /// Returns true. Missing size components default to 0.
    pub fn init(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if occ.is_initialized() {
            return true;
        }
        let holder = occ.as_property_holder().expect("AsPropertyHolder: a null call in the original");
        let mut v = Vec::new();
        let size = if prop_value_vec_f32(&*holder, PROP_OCCUPANT_SIZE, &mut v) {
            let g = |i: usize| v.get(i).copied().unwrap_or(0.0);
            [g(0), g(1), g(2)]
        } else {
            [DEFAULT_OCCUPANT_SIZE; 3]
        };
        set_box_from_size(&self.prop, this, size);
        let mut name = EngineString::new();
        if !prop_value_string(&*holder, PROP_VISUAL_EFFECT_NAME, &mut name) {
            prop_value_string(&*holder, PROP_EXEMPLAR_NAME, &mut name);
        }
        if !name.as_str().is_empty() {
            self.set_controller_template(this, name.as_str());
            self.active.set(1);
        }
        if !occ.is_initialized() {
            self.prop.occ.init(&*occ);
        }
        if self.active.get() != 0
            && self.prop.occ.get_flags() & 2 != 0
            && let Some(c) = self.controller()
        {
            c.activate(true);
        }
        true
    }

    /// If not initialised, returns true.
    /// Otherwise removes the controller from the city's automata controller manager and drops it, then runs base prop occupant shutdown.
    /// Returns true.
    pub fn shutdown(&self, this: &dyn PropSubclassVirtuals) -> bool {
        let occ = this.occupant();
        if !occ.is_initialized() {
            return true;
        }
        if let Some(c) = self.controller() {
            let city = ctx().city();
            if let Some(m) = city.get_automata_controller_manager() {
                m.remove_controller_instance(Some(&c));
            }
            *self.controller.borrow_mut() = None;
        }
        self.prop.shutdown(&*occ);
        true
    }

    /// Writes format version 3, the base prop occupant state, the active flag as a single byte, and the controller template. Returns true only if the stream has no error.
    pub fn write(&self, this: &dyn PropSubclassVirtuals, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let occ = this.occupant();
        if self.prop.write(&*occ, s) {
            s.set_uint8(self.active.get());
            s.set_gz_str(&self.template.borrow());
        }
        !s.get_error()
    }

    /// Reads format version 3, or fails. The base occupant state is read first, and only if that succeeds are the active flag (a byte, where non-zero means true) and the template read. Returns true only if the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return false;
        }
        if self.prop.read(s) {
            let mut b = self.active.get();
            s.get_uint8(&mut b);
            self.active.set(u8::from(b != 0));
            s.get_gz_str(&mut self.template.borrow_mut());
        }
        !s.get_error()
    }

    /// Clamps the orientation to 0..=3 and always returns true.
    pub fn set_orientation(&self, o: i32) -> bool {
        let v = o.max(0);
        self.prop.orientation.set(if v >= 3 { 3 } else { v.trunc::<u8>() });
        true
    }

    /// Deactivates the controller, removes it from the city's automata controller manager, and drops it. If a template is set, adds the controller for that template (state 0), or for `"{template}_{state}"` when a state is set, then activates it with the stored active flag.
    pub fn restart_controller(&self, this: &dyn PropSubclassVirtuals) {
        let active = self.active.get();
        let city = ctx().city();
        let m = city.get_automata_controller_manager();
        if let Some(c) = self.controller() {
            c.activate(false);
            if let Some(m) = m.as_ref() {
                m.remove_controller_instance(Some(&c));
            }
            *self.controller.borrow_mut() = None;
        }
        if self.template.borrow().as_str().is_empty() {
            return;
        }
        let m = m.expect("automata controller manager: a null call in the original");
        let occ = this.occupant();
        let state = self.prop.state.get();
        let name = if state == 0 {
            EngineString::from_str(self.template.borrow().as_str())
        } else {
            EngineString::from_str(&format!("{}_{}", self.template.borrow().as_str(), i32::from(state)))
        };
        let c = m.add_controller_from_template_name(Some(&occ), &name, None);
        *self.controller.borrow_mut() = c;
        this.activate_controller(active != 0);
    }

    /// Stores a new state (as a byte) and restarts the controller.
    pub fn set_state(&self, this: &dyn PropSubclassVirtuals, s: u32) {
        if u32::from(self.prop.state.get()) == s {
            return;
        }
        self.prop.state.set(s.trunc::<u8>());
        self.restart_controller(this);
    }

    /// Stores a different template and restarts the controller.
    pub fn set_controller_template(&self, this: &dyn PropSubclassVirtuals, t: &str) {
        if self.template.borrow().as_str() == t {
            return;
        }
        *self.template.borrow_mut() = EngineString::from_str(t);
        self.restart_controller(this);
    }

    /// Forwards the activation to the controller and records the flag.
    pub fn activate_controller(&self, b: bool) {
        if let Some(c) = self.controller() {
            c.activate(b);
        }
        self.active.set(u8::from(b));
    }
}

/// The PropOccupantInterface face (PropOccupant's slots, the bodies of [`PropOccupantObject`])
/// for an object `$t` whose PropOccupant is `self.$a.$b`; `SetOrientation` and `SetState` go to
/// `self.$o` (the subclass when it overrides them, else the PropOccupant itself). A trailing
/// `hooks` says `$o`'s `SetOrientation` makes virtual calls, so it takes the object as its hooks.
#[macro_export]
macro_rules! isc4_prop_occupant_face {
    (@orient [] $recv:expr, $hooks:expr, $o:expr) => { $recv.set_orientation($o) };
    (@orient [hooks] $recv:expr, $hooks:expr, $o:expr) => { $recv.set_orientation($hooks, $o) };
    ($t:ty, $a:ident . $b:ident, $($o:ident).+ $(, $kind:ident)?) => {
        impl ::av_iface::PropOccupantInterface for $t {
            fn as_occupant(&self) -> Option<::std::rc::Rc<dyn ::av_iface::OccupantInterface>> {
                self.$a.$b.as_occupant(self)
            }
            fn set_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3]) {
                self.$a.$b.set_bounding_box(min_corner, max_corner)
            }
            fn get_prop_placement_properties(&self) -> Option<::std::rc::Rc<::av_iface::PropPlacementProperties>> {
                None
            }
            fn set_prop_placement_properties(&self, _a0: Option<&::std::rc::Rc<::av_iface::PropPlacementProperties>>) {}
            fn get_prop_type(&self) -> u32 {
                self.$a.$b.get_prop_type()
            }
            fn set_prop_type(&self, prop_type: u32) {
                self.$a.$b.set_prop_type(prop_type)
            }
            fn get_orientation(&self) -> u32 {
                self.$a.$b.get_orientation()
            }
            fn set_orientation(&self, orientation: i32) -> bool {
                $crate::isc4_prop_occupant_face!(@orient [$($kind)?] self.$($o).+, self, orientation)
            }
            fn set_state(&self, state: u32) {
                self.$($o).+.set_state(self, state)
            }
            fn get_state(&self) -> u32 {
                self.$a.$b.get_state()
            }
            fn set_time_of_day_range(&self, start_time: f32, end_time: f32) {
                self.$a.$b.set_time_of_day_range(self, start_time, end_time)
            }
            fn get_time_of_day_range(&self, out_start_time: &mut f32, out_end_time: &mut f32) {
                self.$a.$b.get_time_of_day_range(out_start_time, out_end_time)
            }
            fn set_simulator_date_range(&self, start_date: u32, duration: u32, start_month: u8, start_day: u8) {
                self.$a.$b.set_simulator_date_range(self, start_date, duration, start_month, start_day)
            }
            fn tick_simulator_date(&self, current_date: &dyn ::av_iface::DateInterface) {
                self.$a.$b.tick_simulator_date(self, current_date)
            }
            fn set_random_chance(&self, random_chance: u8) {
                self.$a.$b.set_random_chance(random_chance)
            }
            fn get_random_chance(&self) -> u32 {
                self.$a.$b.get_random_chance()
            }
            fn get_prop_timer_bitfield(&self) -> u32 {
                self.$a.$b.get_prop_timer_bitfield()
            }
            fn get_prop_timer_state(&self, prop_timer_mask: ::av_iface::PropOccupantPropTimerMask) -> bool {
                self.$a.$b.get_prop_timer_state(prop_timer_mask)
            }
            fn set_prop_timer_state(&self, prop_timer_mask: ::av_iface::PropOccupantPropTimerMask, prop_timer_state: bool) {
                self.$a.$b.set_prop_timer_state(self, prop_timer_mask, prop_timer_state)
            }
            fn get_prop_usage(&self) -> u32 {
                self.$a.$b.get_prop_usage()
            }
            fn set_prop_usage(&self, prop_usage: u8) {
                self.$a.$b.set_prop_usage(prop_usage)
            }
        }
    };
}

// ---- COM objects of the prop subclasses ------------------------------------------------------

/// The faces an `PropOccupant` subclass object gives besides its own primary interface (the
/// `PropOccupantInterface` face, a message target face, the `OccupantInterface` face, the `Serializable`
/// face; the property holder is the `Occupant` base's), for an object `$t` with the subclass in
/// field `$f`. The subclass's overrides (Init, Shutdown, Write, Read, `SetOrientation`, `SetState`,
/// `GetCLSID`) come from `$f`; `SetPosition` and `SetAllFlags` from `$t`'s `so_set_position` /
/// `so_set_all_flags`; the rest is `PropOccupant`'s / `Occupant`'s (same bodies as
/// [`PropOccupantObject`]). Unlike the original game, one Rc answers every face.
macro_rules! prop_subclass_faces {
    ($t:ty, $f:ident $(, $kind:ident)?) => {
        impl PropOccupantVirtuals for $t {
            fn is_initialized(&self) -> bool {
                self.$f.prop.occ.is_initialized()
            }
            fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
                self.$f.prop.occ.get_placeable_object()
            }
            fn has_property(&self, id: u32) -> bool {
                PropertyHolderInterface::has_property(&**self.$f.prop.occ.holder(), id)
            }
            fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
                Some(self.me() as Rc<dyn OccupantInterface>)
            }
            fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
                Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
            }
            fn set_state(&self, state: u32) {
                self.$f.set_state(self, state)
            }
            fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool {
                self.$f.prop.get_prop_timer_state(mask)
            }
            fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool) {
                self.$f.prop.set_prop_timer_state(self, mask, on)
            }
        }

        impl framework::message2::MessageTarget2Interface for $t {
            /// Message handling is not overridden here, so the default behaviour applies.
            fn do_message(&self, msg: &MessageRef) -> bool {
                self.$f.prop.do_message(self, &**msg)
            }
        }

        crate::isc4_prop_occupant_face!($t, $f.prop, $f $(, $kind)?);

        /// The `Serializable` face.
        impl Serializable for $t {
            fn write(&self, s: &dyn OStream) -> bool {
                self.$f.write(self, s)
            }
            fn read(&self, s: &dyn IStream) -> bool {
                self.$f.read(s)
            }
            fn get_gzclsid(&self) -> u32 {
                self.$f.get_gzclsid()
            }
        }

        /// The `OccupantInterface` face.
        impl OccupantInterface for $t {
            fn as_prop_occupant(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
                Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
            }
            // Occupant messages carry this object as their self handle. Step 5 removed the `&self` query the trait's default used, so a class without this answer posted None and every OccupantInserted subscriber that reads the occupant panicked (integ-11: av_effects at city load).
            fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
                Some(self.me() as Rc<dyn OccupantInterface>)
            }
            fn init(&self) -> bool {
                self.$f.init(self)
            }
            fn shutdown(&self) -> bool {
                self.$f.shutdown(self)
            }
            fn is_initialized(&self) -> bool {
                self.$f.prop.occ.is_initialized()
            }
            fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
                self.$f.prop.occ.as_property_holder()
            }
            fn get_type(&self) -> u32 {
                self.$f.prop.occ.get_type()
            }
            fn get_position(&self, out_position: &mut [f32; 3]) {
                self.$f.prop.get_position(out_position)
            }
            fn set_position(&self, position: &[f32; 3]) {
                self.so_set_position(position)
            }
            fn get_bounding_box(&self, out_corner_min: &mut [f32; 3], out_corner_max: &mut [f32; 3]) {
                self.$f.prop.get_bounding_box(out_corner_min, out_corner_max)
            }
            fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
                self.$f.prop.occ.get_bounding_city_cells(self, out_rect)
            }
            fn set_removal_flags(&self, removal_flags: i32) {
                self.$f.prop.occ.set_removal_flags(removal_flags)
            }
            fn unset_removal_flags(&self, removal_flags: i32) {
                self.$f.prop.occ.unset_removal_flags(removal_flags)
            }
            fn can_remove(&self, remove_arg: i32) -> bool {
                self.$f.prop.occ.can_remove(remove_arg)
            }
            fn post_occupant_message(&self, value: u32, value_arg: u32) {
                self.$f.prop.occ.post_occupant_message(self, value, value_arg)
            }
            fn get_highlight(&self) -> i32 {
                self.$f.prop.occ.get_highlight()
            }
            fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
                self.$f.prop.occ.set_highlight(self, highlight, highlight_flag)
            }
            fn set_visibility(&self, show: bool, show_flag: bool) {
                self.$f.prop.occ.set_visibility(self, show, show_flag)
            }
            fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
                self.$f.prop.occ.get_placeable_object()
            }
            fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
                self.$f.prop.occ.get_or_create_placeable_object()
            }
            fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
                self.$f.prop.occ.set_placeable_object(placeable_object)
            }
            fn is_occupant_group(&self, occupant_group: u32) -> bool {
                self.$f.prop.occ.is_occupant_group(self, occupant_group)
            }
            fn add_occupant_group(&self, group: u32) {
                self.$f.prop.occ.add_occupant_group(self, group)
            }
            fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool {
                self.$f.prop.occ.get_occupant_groups(self, out_groups)
            }
            fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool {
                self.$f.prop.occ.get_occupant_manager_b_box(out_box)
            }
            fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]) {
                self.$f.prop.occ.set_occupant_manager_b_box(b_box)
            }
            fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool {
                self.$f.prop.get_lot_tag(out_lot_tag)
            }
            fn set_lot_tag(&self, lot_tag: u32) {
                self.$f.prop.set_lot_tag(lot_tag)
            }
            fn set_flag(&self, flag_bits: u32) {
                self.$f.prop.occ.set_flag(self, flag_bits)
            }
            fn set_all_flags(&self, all_flags: u32) {
                self.so_set_all_flags(all_flags)
            }
            fn clear_flag(&self, flag_bits: u32) {
                self.$f.prop.occ.clear_flag(self, flag_bits)
            }
            fn is_flag_set(&self, flag_set: u32) -> bool {
                self.$f.prop.occ.is_flag_set(flag_set)
            }
            fn get_flags(&self) -> u32 {
                self.$f.prop.occ.get_flags()
            }
            fn creation_serial(&self) -> u64 {
                self.$f.prop.occ.creation_serial()
            }
        }
    };
}

/// Allocated as a COM object. The allocator and constructor are one step ([`PropOccupantVisualEffect::new`]), the Rc owns the memory, and the object passes itself as the hooks. Exposes the visual effect interface as its primary face, plus [`prop_subclass_faces`].
pub struct VisualEffectObject {
    me: Weak<VisualEffectObject>,
    pub effect: PropOccupantVisualEffect,
}

impl VisualEffectObject {
    /// Creates the COM object and returns it wrapped in an Rc.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), effect: PropOccupantVisualEffect::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PropOccupantVisualEffect outside its Rc")
    }

    /// Sets the position from three floats.
    fn so_set_position(&self, p: &[f32; 3]) {
        self.effect.set_position(self, p);
    }

    /// Sets all flags at once from a u32.
    fn so_set_all_flags(&self, f: u32) {
        self.effect.set_all_flags(f);
    }
}

impl PropSubclassVirtuals for VisualEffectObject {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn message_target(&self) -> Option<TargetRef> {
        Some(self.me() as TargetRef)
    }
    fn add_ref(&self) -> u32 {
        self.effect.add_ref()
    }
    fn release(&self) -> u32 {
        self.effect.release()
    }
    fn get_position(&self, p: &mut [f32; 3]) {
        self.effect.prop.get_position(p);
    }
    fn set_position(&self, p: &[f32; 3]) {
        self.effect.set_position(self, p);
    }
    fn get_orientation(&self) -> u32 {
        self.effect.prop.get_orientation()
    }
    framework::delegate! { to self.effect;
        fn start_effect(&self, b: bool) -> bool;
        fn stop_effect(&self, b: bool) -> bool;
    }
    framework::delegate! { to self.effect, hooks self;
        fn shutdown(&self) -> bool;
    }
    fn activate_controller(&self, _b: bool) {
        unreachable!("cSC4PropOccupantVisualEffect has no ActivateController")
    }
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("cSC4PropOccupantVisualEffect has no cS3DModelInstanceBasic")
    }
}

impl Object for VisualEffectObject {
    // Answers interface queries for this object.
    framework::interfaces! { VisualEffectObject {
        id CLSID_PROP_OCCUPANT_VISUAL_EFFECT => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn av_iface::PropOccupantVisualEffectInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.effect.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.effect.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count.
            framework::refcount::Op::AddRef => self.effect.add_ref(),
            // Decrements the reference count.
            framework::refcount::Op::Release => self.effect.release(),
            framework::refcount::Op::Get => self.effect.prop.occ.ref_count(),
        }
    }
}

/// Implements the visual effect interface for this object.
impl av_iface::PropOccupantVisualEffectInterface for VisualEffectObject {
    /// Returns this object as an occupant.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.effect.as_occupant(self))
    }
    /// Returns the prop occupant view of this object, from its stored prop occupant field.
    fn as_prop_occupant(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.effect;
        /// Starts the visual effect.
        fn start_effect(&self, extra_flag: bool) -> bool;
        /// Stops the visual effect.
        fn stop_effect(&self, extra_flag: bool) -> bool;
    }
    framework::delegate! { to self.effect, hooks self;
        /// Sets the effect type by name.
        fn set_effect_type_name(&self, effect_name: &str) -> bool;
        /// Sets the effect type by numeric id.
        fn set_effect_type_id(&self, effect_type_id: u32) -> bool;
    }
}

prop_subclass_faces!(VisualEffectObject, effect, hooks);

/// Allocated as a COM object. The allocator and constructor are one step ([`PropOccupantAutomataController::new`]), the Rc owns the memory, and the object passes itself as the hooks. Exposes the automata controller interface as its primary face, plus [`prop_subclass_faces`].
pub struct AutomataControllerObject {
    me: Weak<AutomataControllerObject>,
    pub controller: PropOccupantAutomataController,
}

impl AutomataControllerObject {
    /// Creates the COM object and returns it wrapped in an Rc.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), controller: PropOccupantAutomataController::new() })
    }

    fn me(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PropOccupantAutomataController outside its Rc")
    }

    /// Sets the position from three floats.
    fn so_set_position(&self, p: &[f32; 3]) {
        self.controller.set_position(p);
    }

    /// Not overridden, so the base occupant's flag handling applies.
    fn so_set_all_flags(&self, f: u32) {
        self.controller.prop.occ.set_all_flags(f);
    }
}

impl PropSubclassVirtuals for AutomataControllerObject {
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me() as Rc<dyn OccupantInterface>
    }
    fn message_target(&self) -> Option<TargetRef> {
        Some(self.me() as TargetRef)
    }
    fn add_ref(&self) -> u32 {
        self.controller.add_ref()
    }
    fn release(&self) -> u32 {
        self.controller.release()
    }
    fn get_position(&self, p: &mut [f32; 3]) {
        self.controller.prop.get_position(p);
    }
    fn set_position(&self, p: &[f32; 3]) {
        self.controller.set_position(p);
    }
    fn get_orientation(&self) -> u32 {
        self.controller.prop.get_orientation()
    }
    fn shutdown(&self) -> bool {
        self.controller.shutdown(self)
    }
    fn start_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantAutomataController has no StartEffect")
    }
    fn stop_effect(&self, _b: bool) -> bool {
        unreachable!("cSC4PropOccupantAutomataController has no StopEffect")
    }
    fn activate_controller(&self, b: bool) {
        self.controller.activate_controller(b);
    }
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("cSC4PropOccupantAutomataController has no cS3DModelInstanceBasic")
    }
}

impl Object for AutomataControllerObject {
    // Answers interface queries for this object.
    framework::interfaces! { AutomataControllerObject {
        dyn av_iface::PropOccupantAutomataControllerInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::PropOccupantInterface,
        id IID_PROP_OCCUPANT_E9793A65 => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.controller.prop.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.controller.prop.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.controller.add_ref(),
            framework::refcount::Op::Release => self.controller.release(),
            framework::refcount::Op::Get => self.controller.prop.occ.ref_count(),
        }
    }
}

/// Implements the automata controller interface for this object.
impl av_iface::PropOccupantAutomataControllerInterface for AutomataControllerObject {
    /// Returns this object as an occupant.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.controller.as_occupant(self))
    }
    /// Returns the prop occupant view of this object, from its stored prop occupant field.
    fn as_prop_occupant(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        Some(self.me() as Rc<dyn av_iface::PropOccupantInterface>)
    }
    framework::delegate! { to self.controller;
        /// Activates or deactivates the controller.
        fn activate_controller(&self, active: bool);
    }
    framework::delegate! { to self.controller, hooks self;
        /// Sets the controller template by name.
        fn set_controller_template(&self, template_name: &str);
    }
}

prop_subclass_faces!(AutomataControllerObject, controller);

/// The prop subclasses' occupant messages carry the occupant (integ-11 regression).
#[cfg(test)]
mod tests_self_occupant;

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_creation_order;

#[cfg(test)]
mod tests_static_seed;

/// Shifts the bounding box in x and z; the height is unchanged. The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for PropOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let (lo, hi) = (self.bbox_min.get(), self.bbox_max.get());
        self.bbox_min.set([lo[0] + dx, lo[1], lo[2] + dz]);
        self.bbox_max.set([hi[0] + dx, hi[1], hi[2] + dz]);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

/// Shifts the decal centre and the overlay box with it.
impl av_iface::world_translate::WorldTranslate for PropOccupantTerrainDecal {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let c = self.center.get();
        self.center.set([c[0] + dx, c[1] + dz]);
        self.prop.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn prop_box_moves_in_x_and_z_only() {
        let p = PropOccupant::new();
        p.set_bounding_box(&[16.0, 2.0, 32.0], &[20.0, 5.0, 36.0]);
        p.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);
        p.translate_world(64, -2);
        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
        p.get_bounding_box(&mut lo, &mut hi);
        assert_eq!(lo, [16.0 + 1024.0, 2.0, 32.0 - 32.0]);
        assert_eq!(hi, [20.0 + 1024.0, 5.0, 36.0 - 32.0]);
        let mut b = [0u8; 4];
        assert!(!p.occ.get_occupant_manager_b_box(&mut b));
    }

    #[test]
    fn prop_position_is_the_shifted_centre() {
        let p = PropOccupant::new();
        p.set_bounding_box(&[0.0, 1.0, 0.0], &[4.0, 3.0, 8.0]);
        p.translate_world(1, 1);
        let mut pos = [0.0; 3];
        p.get_position(&mut pos);
        assert_eq!(pos, [2.0 + 16.0, 1.0, 4.0 + 16.0]);
    }

    #[test]
    fn zero_shift_changes_nothing() {
        let p = PropOccupant::new();
        p.set_bounding_box(&[1.5, 2.5, 3.5], &[4.5, 5.5, 6.5]);
        p.translate_world(0, 0);
        assert_eq!((p.bbox_min.get(), p.bbox_max.get()), ([1.5, 2.5, 3.5], [4.5, 5.5, 6.5]));
    }

    #[test]
    fn terrain_decal_centre_and_box_move_together() {
        let d = PropOccupantTerrainDecal::new();
        d.prop.set_bounding_box(&[-2.0, -0.1, -2.0], &[2.0, 0.1, 2.0]);
        d.center.set([100.0, 200.0]);
        d.translate_world(3, 5);
        assert_eq!(d.center.get(), [148.0, 280.0]);
        assert_eq!(d.prop.bbox_min.get(), [46.0, -0.1, 78.0]);
        assert_eq!(d.prop.bbox_max.get(), [50.0, 0.1, 82.0]);
    }
}
