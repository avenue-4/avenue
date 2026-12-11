//! The summary of a city stored inside its .sc4 file.
//! [`RegionalCity::read`] feeds the raw record bytes of a .sc4 through [`BytesIStream`] (little-endian) into [`RegionalCity::read_stream`].

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

pub const CLSID_REGIONALCITY: u32 = 0x6a037c24;
pub const IID_REGIONALCITY: u32 = 0x69d2be1d;

/// The members `read` fills (offsets in RegionalCity).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionalCityData {
    pub version: u16,
    /// The position in region cells (64 tiles per cell).
    pub tile_x: i32,
    pub tile_y: i32,
    /// Width and height in region cells: 1, 2 or 4 (64, 128 or 256 tiles).
    /// The city is set up at 1024 m per cell; `tests/region_view.rs` reads 1, 2 and 4 from the sample regions.
    pub size_x: i32,
    pub size_y: i32,
    pub population: i32,
    pub commercial_jobs: i32,
    pub industrial_jobs: i32,
    /// Version 11 or later stores a float, version 10 stores a float times 0.01, otherwise 0.5.
    /// (1056964608 = 0x3f000000).
    pub workforce_percentage: f32,
    pub mayor_rating: i8,
    /// Read gives one byte for version 13 or later, else 2.
    pub difficulty_level: i32,
    pub connections_pending_repair: bool,
    pub city_serial_number: u32,
    pub original_language: i32,
    pub original_country: i32,
    pub last_language: i32,
    pub last_country: i32,
    pub birth_date: u32,
    pub established: u8,
    pub strings: Vec<String>,
    pub world_position_x: f32,
    pub world_position_z: f32,
    pub world_base_elevation: f32,
    pub tutorial_guid: i32,
    /// Whether Init has run.
    pub initialized: bool,
    /// The save file's location.
    pub save_file_path: String,
    /// Maps an unsigned integer to an integer, giving the population of each type
    /// (`GetLocalPopulationSummary`).
    pub population_by_type: BTreeMap<u32, i32>,
    /// Maps an unsigned integer to an integer, giving the extrapolated count of each type.
    pub extrapolated_population: BTreeMap<u32, i32>,
    /// Maps an unsigned integer to an integer, giving the potential count of each type.
    pub potential_population: BTreeMap<u32, i32>,
    /// The 12 rates, indexed as `GetTaxRate`; the constructor sets them to 7.0f (0x40e00000).
    pub tax_rates: [f32; 12],
    /// A list of `ConnectionChange` values.
    pub connection_changes: Vec<ConnectionChange>,
    pub budget: f64,
    pub income: f64,
    /// A map from an integer to a `CommodityStats`.
    pub commodities: BTreeMap<i32, CommodityStats>,
    /// A map from `RegionalCity_PointOfInterestType` to a list of
    /// `RegionalCity_PointOfInterest`.
    pub points_of_interest: BTreeMap<RegionalCity_PointOfInterestType, Vec<RegionalCity_PointOfInterest>>,
}

/// Indices into `RegionalCityData::strings` (Read/Write order).
pub const CITY_NAME: usize = 0; // +0x138
pub const S_160: usize = 1; // +0x160
pub const MAYOR_NAME: usize = 2; // +0x188
pub const S_1B0: usize = 3; // +0x1b0
pub const UTILITY_ADVISOR_NAME: usize = 4; // +0x238
pub const CITY_DESCRIPTION: usize = 5; // +0x1d8
pub const S_200: usize = 6; // +0x200

/// Per-commodity statistics: five f64 values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CommodityStats {
    /// Amount produced.
    pub produced: f64,
    /// Amount demanded.
    pub demanded: f64,
    /// Amount exported.
    pub exported: f64,
    /// Amount imported.
    pub imported: f64,
    /// Cost per unit.
    pub cost_per_unit: f64,
}

/// A pending change to a connection: its type, the cell x and z, and a flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectionChange {
    pub conn_type: i32,
    pub x: i32,
    pub z: i32,
    /// Is 0 from `MarkConnectionsForRemoval`, 1 from `TreatAllIncomingConnectionsAsNew`.
    pub flag: bool,
}

/// `NewCityPrefs` as SetupPreferences/UpdateCityCache use it (the record is
/// [`av_iface::NewCityPrefs`]).
pub use av_iface::NewCityPrefs as NewCityPreferences;

/// Message types that Init and Shutdown register for with the message service.
pub const REGIONAL_CITY_MESSAGES: msg::Subscriptions = msg::subscriptions![
    msg::LoadCityEnd,
    msg::TutorialRestart,
    msg::CityPostInit,
    msg::CityPostShutdown,
    msg::TerrainEdgesReconciled,
];

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Dropping the city frees its maps, lists, strings and change vector; in Rust the members are dropped.
pub struct RegionalCity {
    /// Self handle: `self_rc` and `target` (the city's own `this` for the region and MS2) run from
    /// `&self` interface methods the game calls through `&dyn`; no `Rc` reaches them.
    me: Weak<RegionalCity>,
    pub data: RefCell<RegionalCityData>,
    pub ref_count: framework::refcount::RefCount,
    /// A list of reference-counted `NeighborConnectionInterface` values.
    pub connections: RefCell<Vec<Rc<dyn NeighborConnectionInterface>>>,
    /// A list of reference-counted `NeighborDealInterface` values.
    pub deals: RefCell<Vec<Rc<dyn NeighborDealInterface>>>,
    /// A list of reference-counted `NeighborDealInterface` values: the local deals.
    pub local_deals: RefCell<Vec<Rc<dyn NeighborDealInterface>>>,
}

impl RegionalCity {
    /// Creates a city of size 1x1, with the fraction field at 0.5, the tutorial GUID at -1, all 12 tax rates at 7.0, commodity entries 2, 1 and 3 zeroed and the rest zero.
    /// The difficulty level comes from the preferences; it is 0 when no preferences are installed (as in unit tests without the app).
    pub fn new() -> Rc<RegionalCity> {
        let difficulty_level = ctx().try_preferences().map_or(0, |p| p.i32_at(0x46c));
        let mut d = RegionalCityData {
            difficulty_level,
            size_x: 1,
            size_y: 1,
            workforce_percentage: f32::from_bits(1056964608),
            tutorial_guid: -1,
            tax_rates: [f32::from_bits(1088421888); 12],
            strings: vec![String::new(); 7],
            ..Default::default()
        };
        for k in [2, 1, 3] {
            d.commodities.entry(k).or_default();
        }
        let city = Rc::new_cyclic(|w| RegionalCity {
            me: w.clone(),
            data: RefCell::new(d),
            ref_count: framework::refcount::RefCount::new(0),
            connections: RefCell::new(Vec::new()),
            deals: RefCell::new(Vec::new()),
            local_deals: RefCell::new(Vec::new()),
        });
        framework::concrete_slot::publish_role(&(city.clone() as Rc<dyn Serializable>));
        city
    }
}

/// An IStream over the bytes of a regional-city record (little-endian, a `Str` is a u32
/// length and its bytes), for [`RegionalCity::read`]: the port's `Region::Init` bridge reads the
/// record straight from the .sc4's DBPF, where the original goes through `OpenSaveGame` and a
/// DBSegmentIStream. A read past the end fails, leaves its destination alone and sets the
/// sticky error `GetError` reports. It has no DBSegmentIStreamInterface face unless `segment_stream`
/// is set (the tests), so operator>>(IStream&, VariantInterface&) reads nothing: a record whose
/// connections or deals carry properties does not read back through it (the game reads the
/// record through `ReadRegionalCity` and a real segment stream).
pub struct BytesIStream {
    bytes: Vec<u8>,
    pos: Cell<usize>,
    error: Cell<bool>,
    /// What the interface lookup (0x4999a8f5) answers.
    pub segment_stream: Option<Rc<dyn DBSegmentIStreamInterface>>,
}

impl BytesIStream {
    pub fn new(bytes: Vec<u8>) -> Self {
        BytesIStream { bytes, pos: Cell::new(0), error: Cell::new(false), segment_stream: None }
    }

    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        if self.error.get() {
            return None;
        }
        let p = self.pos.get();
        if let Some(s) = self.bytes.get(p..p + N) {
            self.pos.set(p + N);
            Some(s.try_into().expect("N bytes"))
        } else {
            self.error.set(true);
            None
        }
    }
}

impl Object for BytesIStream {
    // A stack stream of the port: the only face it answers is the DBSegmentIStreamInterface of the
    // segment it reads (the original's DBSegmentIStream answers it with `this`).
    framework::interfaces! { BytesIStream {
        dyn DBSegmentIStreamInterface => |o| o.segment_stream.clone(),
    } }
}

macro_rules! bytes_get {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&self, v: &mut $t) -> bool {
            match self.take::<{ std::mem::size_of::<$t>() }>() {
                Some(b) => {
                    *v = <$t>::from_le_bytes(b);
                    true
                }
                None => false,
            }
        })*
    };
}

impl IStream for BytesIStream {
    /// The stream's DBSegmentIStreamInterface face is a member, not `this` (no self handle needed).
    fn as_db_segment_i_stream(&self) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        self.segment_stream.clone()
    }
    fn skip(&self, n: u32) -> bool {
        let p = self.pos.get().saturating_add(n as usize);
        if self.error.get() || p > self.bytes.len() {
            self.error.set(true);
            return false;
        }
        self.pos.set(p);
        true
    }
    bytes_get!(get_sint8: i8, get_uint8: u8, get_sint16: i16, get_uint16: u16, get_sint32: i32, get_uint32: u32, get_sint64: i64, get_uint64: u64, get_float32: f32, get_float64: f64);
    // The trait method takes the caller's raw buffer of `n` bytes, as the original's does.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn get_rz_char_str(&self, out: &mut [u8]) -> u32 {
        let mut len = 0u32;
        if !self.get_uint32(&mut len) || len as usize >= out.len() || !self.skip(len) {
            return 0;
        }
        let n = len as usize;
        let p = self.pos.get() - n;
        out[..n].copy_from_slice(&self.bytes[p..p + n]);
        out[n] = 0;
        len
    }
    fn get_gz_str(&self, s: &mut EngineString) -> bool {
        let mut len = 0u32;
        if !self.get_uint32(&mut len) || !self.skip(len) {
            return false;
        }
        let p = self.pos.get() - len as usize;
        *s = EngineString::from_str(&String::from_utf8_lossy(&self.bytes[p..p + len as usize]));
        true
    }
    fn get_gz_serializable(&self, obj: &dyn Serializable) -> bool {
        let r = !self.error.get() && obj.read(self);
        if !r {
            self.error.set(true);
        }
        r
    }
    fn get_void(&self, out: &mut [u8]) -> bool {
        if !self.skip(out.len().trunc::<u32>()) {
            return false;
        }
        let p = self.pos.get() - out.len();
        out.copy_from_slice(&self.bytes[p..p + out.len()]);
        true
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
    fn set_user_data(&self, _v: Option<&Rc<dyn VariantInterface>>) {}
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        None
    }
}

/// Reads a byte as a bool and assigns the result even when the read fails, in which case it is false.
fn read_bool(s: &dyn IStream) -> bool {
    let mut b = 0u8;
    s.get_uint8(&mut b);
    b != 0
}

/// Group and instance of the string used for the default name when Read finds the city unfounded (`established == 0`).
pub const DEFAULT_CITY_NAME_STRING: (u32, u32) = (0x6a23_1eaa, 0xaa73_8c4e);
/// The string records Read takes the city and mayor names from (instance = the language).
pub const CITY_NAME_STRING_RECORD: u32 = 0x6aae_e931;
pub const MAYOR_NAME_STRING_RECORD: u32 = 0x6aae_e932;

/// The current language, read from the language manager.
fn lm_language() -> u32 {
    av_iface::prelude::ctx()
        .try_language_manager()
        .expect("RZ::LM() null (the original does not check)")
        .borrow()
        .get_current_language()
}

impl RegionalCity {
    /// The record bytes of a .sc4's regional-city entry through [`BytesIStream`] into
    /// [`Self::read_stream`]. The bytes start with a u16 (1 in the sample saves) ahead of the
    /// version Read checks; the save's stream wrapper consumes it before Read.
    pub fn read(&self, record: &[u8]) -> bool {
        match record.get(2..) {
            Some(b) => self.read_stream(&BytesIStream::new(b.to_vec())),
            None => false,
        }
    }

    /// Reads the city from a stream and returns false at once if a count exceeds its limit. The version must be at most 13.
    /// Then it reads: position, size, population and jobs (signed 32-bit); a float that is read as-is for version 11 and later, multiplied by 0.01 for version 10, and otherwise 0.5; mayor rating (signed 8-bit); the difficulty byte for version 13 and later (2 otherwise), kept only if the city is established, which is read later; a bool; the serial number, birth date and established flag; the seven strings; two floats; worldBaseElevation as a float32; and the tutorial GUID (signed 32-bit), mapped through the tutorial registry's `which_to_guid`.
    /// The three population maps: a u32 count (at most `0x2000_0000`), then a u32 key and s32 value for each, inserted by index. Tax rates: count at most 12, then floats. Connections: count at most `0x10_0000`; each is a new neighbor connection, pushed onto the list and then read through its serializable interface, whose result is ignored. Connection changes: at most `0x10_0000`, each a u32 type, s32 x and z, and a bool. Budget and income as f64.
    /// Commodities: s32 count, unsigned, at most `0x10_0000`; each s32 key is found or inserted zeroed, then produced, demanded, imported, exported and cost are read. Two deal lists, each an s32 count; a new neighbor deal whose read succeeds is pushed, and every one gets its flags set to 128 (true). For version 12 and later, points of interest: a u32 count, then per entry a u32 type, a u32 n, and n x/y/z floats appended to that type's list.
    /// If the city is unestablished, its name is the default name string; the city and mayor names are replaced by the current language's string records from the stream's segment. Returns true when the stream reports no error.
    /// Quirk kept as-is: both deal lists are read into the same list, so the second list written comes back into the first.
    pub fn read_stream(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version > 13 {
            return false;
        }
        let rz_get = |s: &dyn IStream, cur: &mut String| {
            let mut r = EngineString::from_str(cur);
            s.get_gz_str(&mut r);
            *cur = r.as_str().to_string();
        };
        {
            let mut d = self.data.borrow_mut();
            let d = &mut *d;
            d.version = version;
            s.get_sint32(&mut d.tile_x);
            s.get_sint32(&mut d.tile_y);
            s.get_sint32(&mut d.size_x);
            s.get_sint32(&mut d.size_y);
            s.get_sint32(&mut d.population);
            s.get_sint32(&mut d.commercial_jobs);
            s.get_sint32(&mut d.industrial_jobs);
            if version >= 11 {
                let mut f = 0f32;
                s.get_float32(&mut f);
                d.workforce_percentage = f;
            } else if version == 10 {
                let mut f = 0f32;
                s.get_float32(&mut f);
                d.workforce_percentage = f * 0.01f32;
            } else {
                d.workforce_percentage = f32::from_bits(1056964608);
            }
            s.get_sint8(&mut d.mayor_rating);
            let difficulty = if version >= 13 {
                let mut b = 0u8;
                s.get_uint8(&mut b);
                i32::from(b)
            } else {
                2
            };
            d.connections_pending_repair = read_bool(s);
            s.get_uint32(&mut d.city_serial_number);
            s.get_sint32(&mut d.original_language);
            s.get_sint32(&mut d.original_country);
            s.get_sint32(&mut d.last_language);
            s.get_sint32(&mut d.last_country);
            s.get_uint32(&mut d.birth_date);
            s.get_uint8(&mut d.established);
            if d.strings.len() < 7 {
                d.strings.resize(7, String::new());
            }
            for i in [CITY_NAME, S_160, MAYOR_NAME, S_1B0, UTILITY_ADVISOR_NAME, CITY_DESCRIPTION, S_200] {
                rz_get(s, &mut d.strings[i]);
            }
            s.get_float32(&mut d.world_position_x);
            s.get_float32(&mut d.world_position_z);
            s.get_float32(&mut d.world_base_elevation);
            s.get_sint32(&mut d.tutorial_guid);
            if d.established != 0 {
                d.difficulty_level = difficulty;
            }
            // The tutorial registry is only the receiver for `which_to_guid`, which does not read it.
            d.tutorial_guid = AppTutorialRegistry::which_to_guid(d.tutorial_guid);
            let mut key = 0u32;
            let mut val = 0i32;
            for m in [&mut d.population_by_type, &mut d.extrapolated_population, &mut d.potential_population] {
                let mut n = 0u32;
                s.get_uint32(&mut n);
                if n > 0x2000_0000 {
                    return false;
                }
                for _ in 0..n {
                    s.get_uint32(&mut key);
                    s.get_sint32(&mut val);
                    // A truncated or corrupt stream stops the read at the first failure.
                    if s.get_error() {
                        return false;
                    }
                    m.insert(key, val);
                }
            }
            let mut n = 0u32;
            s.get_uint32(&mut n);
            if n > 12 {
                return false;
            }
            for i in 0..n as usize {
                s.get_float32(&mut d.tax_rates[i]);
            }
        }
        let mut n = 0u32;
        s.get_uint32(&mut n);
        if n > 0x10_0000 {
            return false;
        }
        for _ in 0..n {
            let c = ::av_sim::neighbors_simulator::NeighborConnection::new();
            self.connections.borrow_mut().push(c.clone() as Rc<dyn NeighborConnectionInterface>);
            (c.clone() as Rc<dyn Serializable>).read(s);
            if s.get_error() {
                return false;
            }
        }
        let mut n = 0u32;
        s.get_uint32(&mut n);
        if n > 0x10_0000 {
            return false;
        }
        {
            let mut d = self.data.borrow_mut();
            let mut c = ConnectionChange::default();
            for _ in 0..n {
                let mut t = 0u32;
                s.get_uint32(&mut t);
                c.conn_type = t.cast_signed();
                s.get_sint32(&mut c.x);
                s.get_sint32(&mut c.z);
                c.flag = read_bool(s);
                if s.get_error() {
                    return false;
                }
                d.connection_changes.push(c);
            }
            s.get_float64(&mut d.budget);
            s.get_float64(&mut d.income);
            let mut n = 0i32;
            s.get_sint32(&mut n);
            if n.cast_unsigned() > 0x10_0000 {
                return false;
            }
            let mut key = 0i32;
            for _ in 0..n.cast_unsigned() {
                s.get_sint32(&mut key);
                let c = d.commodities.entry(key).or_default();
                s.get_float64(&mut c.produced);
                s.get_float64(&mut c.demanded);
                s.get_float64(&mut c.imported);
                s.get_float64(&mut c.exported);
                s.get_float64(&mut c.cost_per_unit);
                if s.get_error() {
                    return false;
                }
            }
        }
        for _ in 0..2 {
            let mut n = 0i32;
            s.get_sint32(&mut n);
            // A negative count can only come from a corrupt record: reject it instead of looping about 2^32 times.
            if n < 0 {
                return false;
            }
            while n != 0 {
                n -= 1;
                let deal = ::av_sim::neighbors_simulator::NeighborDeal::new();
                if Serializable::read(&*deal, s) {
                    self.deals.borrow_mut().push(deal.clone() as Rc<dyn NeighborDealInterface>);
                }
                deal.set_flags(128, true);
                // A truncated stream stops at the first failed read, however large the count claims to be.
                if s.get_error() {
                    return false;
                }
            }
        }
        if version >= 12 {
            let mut n = 0u32;
            s.get_uint32(&mut n);
            let mut key = 0u32;
            let mut m = 0u32;
            let mut p = RegionalCity_PointOfInterest::default();
            while n != 0 {
                n -= 1;
                s.get_uint32(&mut key);
                s.get_uint32(&mut m);
                if s.get_error() {
                    return false;
                }
                let mut d = self.data.borrow_mut();
                let v = d.points_of_interest.entry(RegionalCity_PointOfInterestType(key)).or_default();
                while m != 0 {
                    m -= 1;
                    s.get_float32(&mut p.x);
                    s.get_float32(&mut p.y);
                    s.get_float32(&mut p.z);
                    if s.get_error() {
                        return false;
                    }
                    v.push(p);
                }
            }
        }
        if self.data.borrow().established == 0 {
            let mut name = self.rz(CITY_NAME);
            ::av_lib::sl_string::load_string(&mut name, DEFAULT_CITY_NAME_STRING.0, DEFAULT_CITY_NAME_STRING.1, None);
            self.set_string(CITY_NAME, name.as_str());
        }
        // The current language is only looked up when there is a segment to read from; the lookup has no side effects.
        // The stream obtained by the interface query is released at once; the segment is then fetched from the stream and converted to a persist-DB segment.
        let seg =
            s.as_db_segment_i_stream().and_then(|is| is.get_segment().and_then(|d| d.as_igz_persist_db_segment()));
        // Unlike the original game, which crashes when a segment is missing, this port keeps the
        // names as read.
        // The DBPF bridge (`BytesIStream`) never provides a segment.
        if let Some(seg) = seg {
            let lang = lm_language();
            let mut name = EngineString::new();
            if ::av_lib::load_save_help_extra::load_string_record(&*seg, CITY_NAME_STRING_RECORD, lang, &mut name) {
                self.set_string(CITY_NAME, name.as_str());
            }
            if ::av_lib::load_save_help_extra::load_string_record(&*seg, MAYOR_NAME_STRING_RECORD, lang, &mut name) {
                self.set_string(MAYOR_NAME, name.as_str());
            }
        }
        !s.get_error()
    }
}

/// Orders two connection changes by the edge each lies on. An edge is 0 if x < 0, 1 if z < 0, otherwise 2, or 3 when x is below the city's X cell count. The lower edge comes first; on the same edge, the smaller x comes first, and when the x values are equal the smaller z comes first (signed comparisons).
pub fn order_along_edge(a: &ConnectionChange, b: &ConnectionChange) -> bool {
    let edge = |c: &ConnectionChange| -> u32 {
        if c.x < 0 {
            0
        } else if c.z < 0 {
            1
        } else {
            let n = ctx().city().cell_count_x();
            u32::from(c.x < n) | 2
        }
    };
    let ea = edge(a);
    let eb = edge(b);
    if ea != eb {
        return ea < eb;
    }
    if a.x == b.x { a.z < b.z } else { a.x < b.x }
}

impl RegionalCity {
    fn self_rc(&self) -> Rc<dyn RegionalCityInterface> {
        self.me.upgrade().expect("cSC4RegionalCity outside its Rc") as Rc<dyn RegionalCityInterface>
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4RegionalCity outside its Rc") as TargetRef
    }

    fn is_me(&self, c: &Rc<dyn RegionalCityInterface>) -> bool {
        Rc::as_ptr(c).cast::<()>() == std::ptr::from_ref::<Self>(self).cast::<()>()
    }

    /// The `SetStr` argument of string `i`.
    fn rz(&self, i: usize) -> EngineString {
        EngineString::from_str(self.data.borrow().strings.get(i).map_or("", String::as_str))
    }

    fn set_string(&self, i: usize, v: &str) {
        let mut d = self.data.borrow_mut();
        if d.strings.len() < 7 {
            d.strings.resize(7, String::new());
        }
        d.strings[i] = v.to_string();
    }

    /// Writes the city in version 13: the scalars, seven strings, the three population maps, 12 tax rates, connections (each through its serializable interface; a failed query writes nothing), the changes, budget and income, commodities (produced, demanded, imported, exported, cost), the two deal lists (the interface query is not checked) and the points of interest. A bool is written as one byte.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(13);
        {
            let d = self.data.borrow();
            s.set_sint32(d.tile_x);
            s.set_sint32(d.tile_y);
            s.set_sint32(d.size_x);
            s.set_sint32(d.size_y);
            s.set_sint32(d.population);
            s.set_sint32(d.commercial_jobs);
            s.set_sint32(d.industrial_jobs);
            s.set_float32(d.workforce_percentage);
            s.set_sint8(d.mayor_rating);
            s.set_uint8(d.difficulty_level.trunc::<u8>());
            s.set_uint8(u8::from(d.connections_pending_repair));
            s.set_uint32(d.city_serial_number);
            s.set_sint32(d.original_language);
            s.set_sint32(d.original_country);
            s.set_sint32(d.last_language);
            s.set_sint32(d.last_country);
            s.set_uint32(d.birth_date);
            s.set_uint8(d.established);
        }
        for i in 0..7 {
            s.set_gz_str(&self.rz(i));
        }
        let d = self.data.borrow();
        s.set_float32(d.world_position_x);
        s.set_float32(d.world_position_z);
        s.set_float32(d.world_base_elevation);
        s.set_sint32(d.tutorial_guid);
        for m in [&d.population_by_type, &d.extrapolated_population, &d.potential_population] {
            s.set_uint32(m.len().trunc::<u32>());
            for (k, v) in m {
                s.set_uint32(*k);
                s.set_sint32(*v);
            }
        }
        s.set_uint32(12);
        for r in &d.tax_rates {
            s.set_float32(*r);
        }
        let conns = self.connections.borrow().clone();
        s.set_uint32(conns.len().trunc::<u32>());
        for c in &conns {
            if let Some(ser) = c.clone().as_serializable() {
                ser.write(s);
            }
        }
        s.set_uint32(d.connection_changes.len().trunc::<u32>());
        for c in &d.connection_changes {
            s.set_uint32(c.conn_type.cast_unsigned());
            s.set_sint32(c.x);
            s.set_sint32(c.z);
            s.set_uint8(u8::from(c.flag));
        }
        s.set_float64(d.budget);
        s.set_float64(d.income);
        s.set_sint32(d.commodities.len().trunc::<i32>());
        for (k, c) in &d.commodities {
            s.set_sint32(*k);
            s.set_float64(c.produced);
            s.set_float64(c.demanded);
            s.set_float64(c.imported);
            s.set_float64(c.exported);
            s.set_float64(c.cost_per_unit);
        }
        for list in [&self.deals, &self.local_deals] {
            let l = list.borrow().clone();
            s.set_sint32(l.len().trunc::<i32>());
            for deal in &l {
                deal.clone()
                    .as_serializable()
                    .expect("deal QI cIGZSerializable (the original does not check)")
                    .write(s);
            }
        }
        s.set_uint32(d.points_of_interest.len().trunc::<u32>());
        for (k, v) in &d.points_of_interest {
            s.set_uint32(k.0);
            s.set_uint32(v.len().trunc::<u32>());
            for p in v {
                s.set_float32(p.x);
                s.set_float32(p.y);
                s.set_float32(p.z);
            }
        }
        !s.get_error()
    }

    /// For each type in the population table, the potential population is the population times 1.1 (at least 1000) when positive, otherwise 0; stored as an integer.
    pub fn calculate_potential_populations(&self, _city: Option<&Rc<dyn CityInterface>>) {
        let mut d = self.data.borrow_mut();
        let src: Vec<(u32, i32)> = d.population_by_type.iter().map(|(k, v)| (*k, *v)).collect();
        for (k, v) in src {
            let p = if v > 0 {
                let f = v.to_f32_lossy() * 1.1f32;
                cvtt(if 1000.0f32 > f { 1000.0f32 } else { f })
            } else {
                0
            };
            d.potential_population.insert(k, p);
        }
    }

    /// Copies each type's population into the extrapolated populations.
    pub fn update_extrapolated_populations(&self, _city: Option<&Rc<dyn CityInterface>>) {
        let mut d = self.data.borrow_mut();
        let src: Vec<(u32, i32)> = d.population_by_type.iter().map(|(k, v)| (*k, *v)).collect();
        for (k, v) in src {
            d.extrapolated_population.insert(k, v);
        }
    }

    /// Every connection whose city on the other side is established gets a change {type, cell, false}, queueing it for removal.
    pub fn mark_connections_for_removal(&self) {
        let ns = ctx().neighbors_sim();
        let mut conns = Vec::new();
        self.get_all_connections(&mut conns);
        for c in &conns {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            if let Some(other) = ns.find_city_on_other_side_of_connection(x, z)
                && other.get_established()
            {
                let t = c.get_type();
                self.data.borrow_mut().connection_changes.push(ConnectionChange { conn_type: t, x, z, flag: false });
            }
        }
    }

    /// Gets the adjacent cities from the neighbors simulator (with the flag set). For each city, looks at its connections; every connection whose city on the other side is this one has its cell converted to a connection cell (result ignored) and a change {type, cell, true} recorded.
    pub fn treat_all_incoming_connections_as_new(&self) {
        let ns = ctx().neighbors_sim();
        let mut cities = Vec::new();
        ns.get_adjacent_cities(&mut cities, true);
        for city in &cities {
            let mut conns = Vec::new();
            city.get_all_connections(&mut conns);
            for c in &conns {
                let other = c.get_city_on_other_side_of_connection();
                if other.as_ref().is_some_and(|o| self.is_me(o)) {
                    let (mut x, mut z) = (0, 0);
                    c.get_connection_cell(&mut x, &mut z);
                    // The original leaves cx/cz as the converter wrote them (it zeroes them first).
                    let (mut cx, mut cz) = (0, 0);
                    ::av_sim::neighbors_simulator::NeighborsSimulator::convert_neighbor_cell_to_connection_cell(
                        &**city, x, z, &mut cx, &mut cz,
                    );
                    let t = c.get_type();
                    self.data.borrow_mut().connection_changes.push(ConnectionChange {
                        conn_type: t,
                        x: cx,
                        z: cz,
                        flag: true,
                    });
                }
            }
        }
    }

    /// Calls repair on each of the city's connections after an import.
    pub fn repair_connections_after_import(&self) {
        let mut conns = Vec::new();
        self.get_all_connections(&mut conns);
        let me = self.self_rc();
        for c in &conns {
            c.repair(Some(&me));
        }
    }

    /// Does nothing without a city and a neighbors simulator. For each deal in src, looks up the region cities at its two cells (this city's side and the other side). When both exist, the deal moves (as a new reference) to dst if it links this city and the current one (when this city is the current one, any deal touching it); it is erased from src only if `erase_moved` is set. When either city is missing, it is always erased. Erasure runs at the end, last first.
    /// A region entry holding no city counts as missing here, so its deal is erased.
    pub fn extract_local_deals(
        &self,
        src: &mut Vec<Rc<dyn NeighborDealInterface>>,
        dst: &mut Vec<Rc<dyn NeighborDealInterface>>,
        erase_moved: bool,
    ) {
        if ctx().try_city().is_none() || ctx().try_neighbors_sim().is_none() {
            return;
        }
        let app = ctx().sc4();
        let region = app.get_region().expect("GetRegion (the original does not check)");
        let current = app.get_regional_city();
        let ptr = |c: &Option<Rc<dyn RegionalCityInterface>>| {
            c.as_ref().map_or(std::ptr::null(), |c| Rc::as_ptr(c).cast::<()>())
        };
        let cur = ptr(&current);
        let me = std::ptr::from_ref::<Self>(self).cast::<()>();
        let mut erase: Vec<usize> = Vec::new();
        for (i, deal) in src.iter().enumerate() {
            let (mut x, mut z) = (0, 0);
            deal.get_region_cell_on_city_side_of_connection(&mut x, &mut z);
            let c1 = region.get_city(x, z);
            deal.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
            let c2 = region.get_city(x, z);
            if c1.is_none() || c2.is_none() {
                erase.push(i);
                continue;
            }
            let (p1, p2) = (ptr(&c1), ptr(&c2));
            let moved =
                if me == cur { p1 == cur || p2 == cur } else { (p1 == cur && p2 == me) || (p1 == me && p2 == cur) };
            if moved {
                dst.push(deal.clone());
                if erase_moved {
                    erase.push(i);
                }
            }
        }
        for i in erase.into_iter().rev() {
            src.remove(i);
        }
    }

    /// For each deal with a city on the other side and without flag 0xbc, of a type from 0x4773ffe0 to 0x4773ffe5: the commodity is 1, 1, 2, 2, 3, 3 by type. Even types add the amount to imported (if this is not the other city) or exported (if it is); odd types do the reverse.
    pub fn update_import_export_deal(&self, deal: &dyn NeighborDealInterface) {
        let Some(other) = deal.get_city_on_other_side_of_connection() else { return };
        if deal.check_flags_or(0xbc) {
            return;
        }
        let amount = deal.get_amount();
        let t = deal.get_type().wrapping_sub(0x4773ffe0).cast_unsigned();
        if t > 5 {
            return;
        }
        let key = (t / 2 + 1).cast_signed();
        let not_other = !self.is_me(&other);
        let mut d = self.data.borrow_mut();
        let c = d.commodities.entry(key).or_default();
        let to_imported = if t.is_multiple_of(2) { not_other } else { !not_other };
        let slot = if to_imported { &mut c.imported } else { &mut c.exported };
        *slot += f64::from(amount);
    }

    fn commodity<R>(&self, k: i32, f: impl FnOnce(&mut CommodityStats) -> R) -> R {
        f(self.data.borrow_mut().commodities.entry(k).or_default())
    }
}

/// The setters of cCommodityStats store 0 for a negative value (`!(x < 0.0)`, so NaN stays).
fn non_negative(x: f64) -> f64 {
    if x < 0.0 { 0.0 } else { x }
}

impl Object for RegionalCity {
    // Query returns the base interface for IDs 0x69d2be1d and 1, and the sub-interface pointers for 0xe4fda3d4 and 0x452294aa.
    // AddRef increments the reference count. Release: if the count is below 2 it shuts down and deletes the city (the last Rc being dropped); otherwise it decrements.
    framework::interfaces! { RegionalCity [ref_count => |o| { RegionalCityInterface::shutdown(o); o.ref_count.set(0); }] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn RegionalCityInterface,
    } }
}

impl Serializable for RegionalCity {
    /// Writes the city to the output stream (see [`RegionalCity::write_impl`]).
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_impl(stream)
    }
    /// Reads the city from the input stream (see [`RegionalCity::read_stream`]).
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_stream(stream)
    }
    framework::gzclsid! {
        /// Returns the class identifier of a regional city.
        return CLSID_REGIONALCITY
    }
}

/// In this port the city pointer of a message travels in the message's `Object` (as av_advisors'
/// `msg_unknown`), compared by object address; both null also compare equal.
fn void1_is_city(msg: &MessageRef, city: Option<&Rc<dyn CityInterface>>) -> bool {
    let void1 = msg.get_unknown().map(|u| Rc::as_ptr(&u).cast::<()>() as usize);
    void1 == city.map(|c| Rc::as_ptr(c).cast::<()>() as usize)
}

/// `CreateSymmetricConnections`: the connection types whose bit is set here alternate (`btl` of
/// 0x1108: types 3, 8 and 12) in the first pass.
pub const SYMMETRIC_ALTERNATING_TYPES: u32 = 0x1108;
/// The connection types (minus one) placed through a network tool (`3839 >> (type - 1)`, types
/// 1..8 and 10..12); the rest only get the neighbor connection.
pub const SYMMETRIC_TOOL_TYPES: u32 = 3839;
/// Network type for each connection type, indexed by connection type minus one.
pub const CONNECTION_NETWORK_TYPE: [i32; 12] = [1, 0, 2, 5, 4, 7, 8, 6, 1, 11, 9, 12];
/// View level of the demolition filter for each connection type, indexed by connection type minus one.
pub const CONNECTION_VIEW_LEVEL: [i32; 12] = [1, 1, 1, 1, 3, 2, 1, 1, 1, 1, 1, 1];
/// The occupant type of the network occupants (`-948781160`).
pub const OCC_TYPE_NETWORK: u32 = 0xc772_bf98;
/// The pipe occupant types of connection type 4 (`680580318`, `160477930`).
pub const OCC_TYPE_PIPE: u32 = 0x2890_d4de;
pub const OCC_TYPE_PIPE_2: u32 = 0x0990_b2ea;
/// The edge bits the neighbor test reads (`& 0x4040404`): bit 2 of each edge byte.
pub const EDGE_NEIGHBOR_BITS: i32 = 0x0404_0404;
/// Message posted when symmetric connections have been created.
/// The power simulator's idle work does nothing until it receives this message; the plumbing and neighbors simulators also wait for it.
pub const MSG_SYMMETRIC_CONNECTIONS_DONE: u32 = <msg::SymmetricConnectionsDone as MessageId>::ID;

/// The services `CreateSymmetricConnections` reads (the SL globals; `SL::NetworkManager()` is
/// `spCity->GetNetworkManager()`).
struct SymmetricServices {
    city: Rc<dyn CityInterface>,
    neighbors: Rc<dyn NeighborsSimulatorInterface>,
    om: Rc<dyn OccupantManagerInterface>,
}

impl SymmetricServices {
    /// The network occupants of the cell `cell`, found with `get_occupants_by_standard_city_cells`
    /// using the cell as both corners, the given type and mask -1. Each one of network type `net`
    /// gets `f(edges)` as its edge flags, read and written through its network occupant interface.
    /// The list is then released. Returns the neighbor bits of the last one changed (0 when none).
    fn rewrite_edges(&self, cell: [i32; 2], net: u32, f: &dyn Fn(i32) -> i32) -> i32 {
        let mut list = Vec::new();
        self.om.get_occupants_by_standard_city_cells(&mut list, Some(&cell), Some(&cell), OCC_TYPE_NETWORK, u32::MAX);
        let mut bits = 0;
        for occ in &list {
            let Some(no) = occ.as_network_occupant() else { continue };
            let ty = NetworkManager_eNetworkType(net);
            if no.is_of_type(ty) {
                let e = no.get_edge_types_flag(ty);
                no.set_edge_types_flag(ty, f(e).cast_unsigned());
                bits = e & EDGE_NEIGHBOR_BITS;
            }
        }
        self.om.release_occupant_list(&mut list);
        bits
    }

    /// The first rewrite and, when it found neighbor bits, the same on the cell they point to
    /// (bit 2 of byte 0: x - 1; byte 1: z - 1; byte 2: x + 1; byte 3: z + 1, tested in that
    /// order).
    fn rewrite_edges_and_neighbor(&self, mut cell: [i32; 2], net: u32, f: &dyn Fn(i32) -> i32) {
        let bits = self.rewrite_edges(cell, net, f);
        if bits == 0 {
            return;
        }
        if bits & 4 != 0 {
            cell[0] -= 1;
        } else if (bits >> 8) & 4 != 0 {
            cell[1] -= 1;
        } else if bits & 0x40000 != 0 {
            cell[0] += 1;
        } else if bits & 0x0400_0000 != 0 {
            cell[1] += 1;
        }
        let mut list = Vec::new();
        self.om.get_occupants_by_standard_city_cells(&mut list, Some(&cell), Some(&cell), OCC_TYPE_NETWORK, u32::MAX);
        for occ in &list {
            let Some(no) = occ.as_network_occupant() else { continue };
            let ty = NetworkManager_eNetworkType(net);
            if no.is_of_type(ty) {
                let e = no.get_edge_types_flag(ty);
                no.set_edge_types_flag(ty, f(e).cast_unsigned());
            }
        }
        self.om.release_occupant_list(&mut list);
    }
}

/// The edge rectangle of a change as (x, x2, z, z2), and the edge byte's shift.
/// West (x < 0): x 0..2 at z. North (z < 0): z 0..2 at x. Otherwise, east of the city when x is inside (z from `count_z` - 1 down to -3, shift 24); south otherwise (x from `count_x` - 1 down to -3, shift 16).
pub fn connection_edge_cells(c: &ConnectionChange, count_x: i32, count_z: i32) -> ([i32; 4], u32) {
    let (x, z) = (c.x, c.z);
    if x < 0 {
        ([0, 2, z, z], 0)
    } else if z < 0 {
        ([x, x, 0, 2], 8)
    } else if x < count_x {
        ([x, x, count_z - 1, count_z - 3], 24)
    } else {
        ([count_x - 1, count_x - 3, z, z], 16)
    }
}

/// The two bit vectors of the first pass: `remove` (set to 1s) and `flag` (set to 0s), one per change. A flagged change of an alternating type counts; the odd ones get remove 0.
/// Its flag is (count even) xor (z < `count_z`) when x >= 0, otherwise count even, xor'd with whether the tuning byte is zero.
pub fn symmetric_connection_bits(changes: &[ConnectionChange], count_z: i32, tuning_17d: u8) -> (Vec<bool>, Vec<bool>) {
    let mut remove = vec![true; changes.len()];
    let mut flag = vec![false; changes.len()];
    let mut n = 0u32;
    for (i, c) in changes.iter().enumerate() {
        if !c.flag
            || c.conn_type.cast_unsigned() > 12
            || (SYMMETRIC_ALTERNATING_TYPES >> c.conn_type.cast_unsigned()) & 1 == 0
        {
            continue;
        }
        n = n.wrapping_add(1);
        let even = n & 1 == 0;
        remove[i] = even;
        let mut v = even;
        if c.x >= 0 {
            v = even ^ (c.z < count_z);
        }
        flag[i] = (tuning_17d == 0) ^ v;
    }
    (remove, flag)
}

/// An element with a later one of the same type and cell (the bool is not compared) is erased, shifting the rest down, and the same position is tested again. The last of each stays.
pub fn dedup_connection_changes(v: &mut Vec<ConnectionChange>) {
    let mut i = 0;
    while i < v.len() {
        let c = v[i];
        if v[i + 1..].iter().any(|d| d.conn_type == c.conn_type && d.x == c.x && d.z == c.z) {
            v.remove(i);
        } else {
            i += 1;
        }
    }
}

impl RegionalCity {
    /// Creates the symmetric connections for the pending changes. The changes are deduplicated ([`dedup_connection_changes`]) and sorted along the city's edges ([`order_along_edge`]), and the first-pass bits are computed ([`symmetric_connection_bits`]).
    /// Then, for each change, using its edge cells ([`connection_edge_cells`]) and the edge byte mask `255 << shift`:
    /// - a type without a network tool: the neighbors simulator creates the connection (type, x, z, flag);
    /// - otherwise the stored tool for its network type is used (none: nothing), added as a reference. A change without the bool: when the connection exists, it is deleted, the edge byte is cleared on the edge cell's network occupants and their neighbor's, the tool is initialised, and network occupants are placed over the cell. With the bool and no connection yet: when `remove`, the edge rectangle is demolished (as a region of 1s minus cells with a network occupant; for pipes, an occupant of type 0x2890d4de or 0x0990b2ea) with a filter of the type's view level, the tool is initialised, and for pipes zones are placed. Then the connection is created; when `remove`, network occupants are placed over the rectangle, the connection is deleted when no occupant of the network (any for pipes) is at the edge cell, the edge byte is set to 2 there and at the neighbor, and network occupants are placed again. The tool is shut down and released.
    ///   Then the changes are cleared and message 0x6ac284f3 is posted on the message service with its flag set to false.
    ///   No borrow of the city is held while the services run: the sorted changes are copied out, and the changes are cleared at the end.
    fn create_symmetric_connections(&self) {
        let city = ctx().city();
        let neighbors = ctx().neighbors_sim();
        let om = ctx().occupant_manager();
        let svc = SymmetricServices { city: city.clone(), neighbors, om };
        let count_x = city.cell_count_x();
        let count_z = city.cell_count_z();
        let changes = {
            let mut d = self.data.borrow_mut();
            dedup_connection_changes(&mut d.connection_changes);
            d.connection_changes.clone()
        };
        let mut changes = changes;
        framework::libcxx::sort(&mut changes, order_along_edge);
        self.data.borrow_mut().connection_changes = changes.clone();
        // sTuningParams is a RefCell the automata managers hold; only read here (shared borrow).
        let tuning_17d = ::av_automata::automata::tuning_params_handle().borrow().bytes_17c[1];
        let (remove, flag) = symmetric_connection_bits(&changes, count_z, tuning_17d);
        for (i, c) in changes.iter().enumerate() {
            self.symmetric_connection(&svc, c, remove[i], flag[i], count_x, count_z);
        }
        self.data.borrow_mut().connection_changes.clear();
        // The catalog entry carries no payload, so the message is built bare with its type.
        let msg = framework::message2::StandardMessage::with_type(MSG_SYMMETRIC_CONNECTIONS_DONE);
        ctx().ms2().message_post(&(msg.clone() as MessageRef), false);
    }

    /// Handles one change from [`create_symmetric_connections`].
    fn symmetric_connection(
        &self,
        svc: &SymmetricServices,
        c: &ConnectionChange,
        remove: bool,
        connected: bool,
        count_x: i32,
        count_z: i32,
    ) {
        let ([x1, x2, z1, z2], shift) = connection_edge_cells(c, count_x, count_z);
        let mask = 255i32.wrapping_shl(shift);
        let two = 2i32.wrapping_shl(shift);
        let ct = NeighborsSimulator_ConnectionType(c.conn_type.cast_unsigned());
        let k = (c.conn_type.cast_unsigned()).wrapping_sub(1);
        if k >= 12 || (SYMMETRIC_TOOL_TYPES >> k) & 1 == 0 {
            svc.neighbors.create_connection(ct, c.x, c.z, connected);
            return;
        }
        let net = CONNECTION_NETWORK_TYPE[k as usize].cast_unsigned();
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (not checked)");
        let Some(tool) = nm.get_network_tool(NetworkManager_eNetworkType(net), false) else { return };
        if !c.flag {
            if svc.neighbors.find_connection(ct, c.x, c.z).is_some() {
                svc.neighbors.delete_connection(ct, c.x, c.z);
                svc.rewrite_edges_and_neighbor([x1, z1], net, &|e| !mask & e);
                tool.init();
                tool.place_network_occupants(x1, z1, x1, z1, 0, None, true, -1);
            }
        } else if svc.neighbors.find_connection(ct, c.x, c.z).is_none() {
            if remove {
                self.clear_edge_region(svc, c, &*tool, [x1, x2, z1, z2], k);
            }
            svc.neighbors.create_connection(ct, c.x, c.z, connected);
            if remove {
                tool.place_network_occupants(x1, z1, x2, z2, 0, None, true, -1);
                let cell = [x1, z1];
                let mut list = Vec::new();
                let ty = if c.conn_type == 4 { OCC_TYPE_PIPE } else { OCC_TYPE_NETWORK };
                svc.om.get_occupants_by_standard_city_cells(&mut list, Some(&cell), Some(&cell), ty, u32::MAX);
                let found = list.iter().any(|occ| {
                    if c.conn_type == 4 {
                        return true;
                    }
                    let Some(no) = occ.as_network_occupant() else { return false };
                    no.is_of_type(NetworkManager_eNetworkType(net))
                });
                svc.om.release_occupant_list(&mut list);
                if !found {
                    svc.neighbors.delete_connection(ct, c.x, c.z);
                }
                svc.rewrite_edges_and_neighbor(cell, net, &|e| (e & !mask) | two);
                tool.place_network_occupants(x1, z1, x2, z2, 0, None, true, -1);
            }
        }
        tool.shutdown();
    }

    /// Demolishes the incoming connection's edge rectangle (corners ordered) as a region whose cells all start as 1s. A cell (iterating x in the outer loop, both bounds inclusive) is cleared when it has a network occupant: for pipes, the first occupant of type 0x2890d4de, otherwise of type 0x0990b2ea; for other types, the traffic network's occupant lookup (not checked for a missing network).
    /// The region is demolished with a filter of the type's view level, the tool is initialised, and for pipes zones are placed over the region.
    fn clear_edge_region(
        &self,
        svc: &SymmetricServices,
        c: &ConnectionChange,
        tool: &dyn NetworkToolInterface,
        r: [i32; 4],
        k: u32,
    ) {
        let [x1, x2, z1, z2] = r;
        let traffic = svc.city.get_traffic_network();
        let (lx, hx) = if x1 > x2 { (x2, x1) } else { (x1, x2) };
        let (lz, hz) = if z1 > z2 { (z2, z1) } else { (z1, z2) };
        let bounds = GridRect { x1: lx, y1: lz, x2: hx, y2: hz };
        let w = (hx.cast_unsigned()).wrapping_add(1).wrapping_sub(lx.cast_unsigned());
        let h = (hz.cast_unsigned()).wrapping_add(1).wrapping_sub(lz.cast_unsigned());
        let mut cm = framework::landfill_zone::BoolCellMap::new(w, h, true);
        let level = CONNECTION_VIEW_LEVEL[k as usize].cast_unsigned();
        let mut x = lx;
        loop {
            let mut z = lz;
            loop {
                let occupied = if c.conn_type == 4 {
                    let mut o = None;
                    svc.om.get_first_occupant_by_standard_city_cell(&mut o, x, z, OCC_TYPE_PIPE);
                    if o.is_none() {
                        let mut o2 = None;
                        svc.om.get_first_occupant_by_standard_city_cell(&mut o2, x, z, OCC_TYPE_PIPE_2);
                        o2.is_some()
                    } else {
                        true
                    }
                } else {
                    traffic.as_ref().expect("GetTrafficNetwork (not checked)").find_network_occupant(x, z).is_some()
                };
                if occupied {
                    let i = x.wrapping_sub(lx).cast_unsigned();
                    let j = z.wrapping_sub(lz).cast_unsigned();
                    // `rol(0xfffffffe, j)`: the bit j & 31 cleared.
                    cm.cells[i as usize][(j >> 5) as usize] &= 0xffff_fffeu32.rotate_left(j & 31);
                }
                let more = z < hz;
                z = z.wrapping_add(1);
                if !more {
                    break;
                }
            }
            let more = x < hx;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
        let mut region = CellRegion {
            bounds,
            unused_10: 0,
            width: cm.size_x,
            height: cm.size_z,
            row_word_count: cm.words,
            rows: std::mem::take(&mut cm.cells),
        };
        let filter =
            Rc::new(::av_lib::occupant_filter::ViewLevelOccupantFilter::new(level)) as Rc<dyn OccupantFilterInterface>;
        let demolition = ctx().demolition();
        demolition.demolish_region(
            true,
            &region,
            Demolition_PrivilegeType(0),
            1,
            false,
            Some(&filter),
            None,
            None,
            None,
            0,
            0,
        );
        tool.init();
        if c.conn_type == 4 {
            let zm = ctx().zone_manager();
            zm.place_zone(&mut region, 0, true, true, false, true, false, None, None, None);
        }
    }
}

impl MessageTarget2Interface for RegionalCity {
    /// Handles a message, and only acts when this is the current regional city and a city is attached.
    /// On a city-update message, refreshes the city cache, recalculates potential populations and
    /// updates extrapolated populations. On a second city-update message, refreshes only the
    /// city cache.
    /// On the edges-reconciled terrain message (the flag is the message's third data field), clears
    /// pending connection changes. Existing connections are marked for removal when the pending-removal
    /// flag is set, and incoming connections are treated as new according to their established state.
    /// Then it creates symmetric connections and clears the flag.
    /// On the two deal-move messages, moves the local deals (`local_deals`, taken from the back)
    /// onto `deals`.
    /// Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        if t != <msg::LoadCityEnd as MessageId>::ID {
            let city = ctx().try_city();
            if t != <msg::CityPostShutdown as MessageId>::ID {
                let app = ctx().sc4();
                let is_cur = app.get_regional_city().as_ref().is_some_and(|c| self.is_me(c));
                msg::match_msg!(msg {
                    msg::TutorialRestart(_) => {
                        if city.is_none() || !is_cur {
                            return true;
                        }
                        RegionalCityInterface::update_city_cache_from_city(self, city.as_ref());
                        self.calculate_potential_populations(None);
                        self.update_extrapolated_populations(None);
                        return true;
                    }
                                    msg::TerrainEdgesReconciled(_) => {
                        let Some(city) = city.filter(|_| is_cur) else { return true };
                        msg.get_data(1);
                        msg.get_data(2);
                        let v6 = msg.get_data(3);
                        let established = city.get_established();
                        let v9 = self.data.borrow().connections_pending_repair;
                        if v6 == 0 && established {
                            if v9 {
                                self.data.borrow_mut().connection_changes.clear();
                                self.mark_connections_for_removal();
                                if self.data.borrow().connections_pending_repair {
                                    self.treat_all_incoming_connections_as_new();
                                }
                            }
                        } else {
                            self.data.borrow_mut().connection_changes.clear();
                            if v9 {
                                self.mark_connections_for_removal();
                            }
                            self.treat_all_incoming_connections_as_new();
                        }
                        self.create_symmetric_connections();
                        self.data.borrow_mut().connections_pending_repair = false;
                        return true;
                    }
                    msg::CityPostInit(_) => {
                        if city.is_none() || !is_cur {
                            return true;
                        }
                        RegionalCityInterface::update_city_cache_from_city(self, city.as_ref());
                        return true;
                    }
                    _ => return true,
                });
            }
            if !void1_is_city(msg, city.as_ref()) {
                let app = ctx().sc4();
                let _ = app.get_regional_city();
                return true;
            }
        }
        loop {
            let Some(d) = self.local_deals.borrow_mut().pop() else { break };
            self.deals.borrow_mut().push(d);
        }
        true
    }
}

impl RegionalCityInterface for RegionalCity {
    /// Initialises the class once: marks it as initialised and subscribes to the five regional city messages.
    fn init(&self) -> bool {
        if self.data.borrow().initialized {
            return true;
        }
        self.data.borrow_mut().initialized = true;
        THREAD_STATE.with(|tls| tls.static_initialized.set(true));
        let ms2 = ms2().expect("SL::spMS2 (the original does not check)");
        let t = self.target();
        REGIONAL_CITY_MESSAGES.add(&*ms2, &t);
        true
    }
    /// Shuts down once: unsubscribes from the five regional city messages, then clears the connections and both deal lists.
    fn shutdown(&self) -> bool {
        if !self.data.borrow().initialized {
            return true;
        }
        self.data.borrow_mut().initialized = false;
        let ms2 = ms2().expect("SL::spMS2 (the original does not check)");
        let t = self.target();
        REGIONAL_CITY_MESSAGES.remove(&*ms2, &t);
        self.connections.borrow_mut().clear();
        self.deals.borrow_mut().clear();
        self.local_deals.borrow_mut().clear();
        true
    }
    /// Returns the city's position as (x, y).
    fn get_position(&self, out_x: &mut i32, out_y: &mut i32) {
        let d = self.data.borrow();
        *out_x = d.tile_x;
        *out_y = d.tile_y;
    }
    /// Sets the city's position to (x, y).
    /// When `move_deals` is set, sets the pending-removal flag to 1, repairs connections after import,
    /// and shifts both region cells of every deal in both deal lists by the same offset.
    fn set_position(&self, new_x: i32, new_y: i32, move_deals: bool) {
        let (old_x, old_y) = {
            let mut d = self.data.borrow_mut();
            let old = (d.tile_x, d.tile_y);
            d.tile_x = new_x;
            d.tile_y = new_y;
            old
        };
        if !move_deals {
            return;
        }
        self.data.borrow_mut().connections_pending_repair = true;
        self.repair_connections_after_import();
        let (dx, dz) = {
            let d = self.data.borrow();
            (d.tile_x.wrapping_sub(old_x), d.tile_y.wrapping_sub(old_y))
        };
        let shift = |deal: &Rc<dyn NeighborDealInterface>| {
            let (mut x, mut z) = (old_x, old_y);
            deal.get_region_cell_on_city_side_of_connection(&mut x, &mut z);
            deal.set_region_cell_on_city_side_of_connection(x.wrapping_add(dx), z.wrapping_add(dz));
            deal.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
            deal.set_region_cell_on_other_side_of_connection(x.wrapping_add(dx), z.wrapping_add(dz));
        };
        let deals = self.deals.borrow().clone();
        deals.iter().for_each(shift);
        let local = self.local_deals.borrow().clone();
        local.iter().for_each(shift);
    }
    /// Returns the city size as (width, height).
    fn get_city_size(&self, out_width: &mut i32, out_height: &mut i32) {
        let d = self.data.borrow();
        *out_width = d.size_x;
        *out_height = d.size_y;
    }
    /// Sets the city size.
    fn set_city_size(&self, width: i32, height: i32) {
        let mut d = self.data.borrow_mut();
        d.size_x = width;
        d.size_y = height;
    }
    /// Returns the population.
    fn get_population(&self) -> i32 {
        self.data.borrow().population
    }
    /// Returns the commercial jobs.
    fn get_commercial_jobs(&self) -> i32 {
        self.data.borrow().commercial_jobs
    }
    /// Returns the industrial jobs.
    fn get_industrial_jobs(&self) -> i32 {
        self.data.borrow().industrial_jobs
    }
    /// Returns the workforce percentage.
    fn get_workforce_percentage(&self) -> Percentage {
        Percentage(self.data.borrow().workforce_percentage)
    }
    /// Returns the mayor rating, sign-extended.
    fn get_mayor_rating(&self) -> i32 {
        i32::from(self.data.borrow().mayor_rating)
    }
    /// Returns the difficulty level.
    fn get_difficulty_level(&self) -> i32 {
        self.data.borrow().difficulty_level
    }
    /// Returns the tax rate for one of the twelve known tax-rate codes, read from the twelve stored rates.
    /// Any other code returns 7.0.
    fn get_tax_rate(&self, code: u32) -> f32 {
        const KEYS: [u32; 12] =
            [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];
        match KEYS.iter().position(|k| *k == code) {
            Some(i) => self.data.borrow().tax_rates[i],
            None => f32::from_bits(0x40e00000),
        }
    }
    /// Returns the population for the given type, or 0 if none is recorded.
    /// Does not insert an entry.
    fn get_population_by_type(&self, pop_type: u32) -> i32 {
        self.data.borrow().population_by_type.get(&pop_type).copied().unwrap_or(0)
    }
    /// Returns the extrapolated population for the given type if one is recorded.
    /// Otherwise returns the current population for that type.
    fn get_extrapolated_population(&self, pop_type: u32) -> i32 {
        let v = self.data.borrow().extrapolated_population.get(&pop_type).copied();
        match v {
            Some(v) => v,
            None => self.get_population_by_type(pop_type),
        }
    }
    /// Returns the non-negative difference between the allowable and extrapolated population for the type, floored at 0.
    /// Missing entries are inserted as 0 in both maps, allowable first.
    fn get_allowable_extrapolation(&self, pop_type: u32) -> i32 {
        let mut d = self.data.borrow_mut();
        let p = *d.potential_population.entry(pop_type).or_insert(0);
        let e = *d.extrapolated_population.entry(pop_type).or_insert(0);
        let v = p.wrapping_sub(e);
        if v < 0 { 0 } else { v }
    }
    /// Adds growth to the extrapolated population for the type, truncating to an integer.
    /// A missing entry starts at 0.
    fn extrapolate_growth(&self, pop_type: u32, growth: f32) {
        let mut d = self.data.borrow_mut();
        let v = d.extrapolated_population.entry(pop_type).or_insert(0);
        *v = cvtt((*v).to_f32_lossy() + growth);
    }
    /// Finds the first connection with the given type and cell, if one exists.
    fn find_connection(&self, conn_type: i32, cell_x: i32, cell_z: i32) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let conns = self.connections.borrow().clone();
        for c in conns {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            let t = c.get_type();
            if t == conn_type && x == cell_x && z == cell_z {
                return Some(c);
            }
        }
        None
    }
    /// Clears the output list and fills it with copies of all connections.
    fn get_all_connections(&self, out_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        out_connections.clear();
        out_connections.extend(self.connections.borrow().iter().cloned());
    }
    /// Records a symmetric connection change for the given connection, containing its type, the neighbour cell derived from its connection cell, and the flag.
    /// The result of the cell conversion is ignored.
    fn change_symmetric_connection(
        &self,
        neighbor_connection: Option<&Rc<dyn NeighborConnectionInterface>>,
        is_added: bool,
    ) {
        let c = neighbor_connection.expect("cISC4NeighborConnection* (the original does not check)");
        let (mut x, mut z) = (0, 0);
        c.get_connection_cell(&mut x, &mut z);
        let (mut rx, mut rz, mut nx, mut nz) = (0, 0, 0, 0);
        let mut other: Option<Rc<dyn RegionalCityInterface>> = None;
        ::av_sim::neighbors_simulator::NeighborsSimulator::convert_connection_cell_to_neighbor_cell(
            x, z, &mut rx, &mut rz, &mut other, &mut nx, &mut nz,
        );
        let t = c.get_type();
        self.data.borrow_mut().connection_changes.push(ConnectionChange { conn_type: t, x: nx, z: nz, flag: is_added });
    }
    /// Fills the new-city preferences from this city's stored city name, mayor name and difficulty.
    fn setup_preferences(&self, out_preferences: &mut NewCityPrefs) {
        let p = out_preferences;
        let d = self.data.borrow();
        p.city_name = d.strings[CITY_NAME].clone();
        p.mayor_name = d.strings[MAYOR_NAME].clone();
        p.difficulty_level = d.difficulty_level;
    }
    /// Refreshes the cached city name, mayor name and difficulty from the preferences.
    /// The save path becomes the drive and directory of the given path, plus the city name and a `.sc4` extension.
    fn update_city_cache_from_preferences(&self, preferences: &mut NewCityPrefs) {
        let p = &*preferences;
        self.set_string(CITY_NAME, &p.city_name);
        self.set_string(MAYOR_NAME, &p.mayor_name);
        let mut d = self.data.borrow_mut();
        d.difficulty_level = p.difficulty_level;
        let path = framework::path::Path::from_path(&d.save_file_path);
        d.save_file_path = format!("{}{}{}.sc4", path.drive(), path.directory(), p.city_name);
    }
    /// Configures the city with the mayor name, city name, difficulty, a save path derived from the city name, and the size.
    /// The size is the stored width and height shifted left by 10 bits, converted to floats.
    fn setup_city(&self, city_opt: Option<&Rc<dyn CityInterface>>) {
        let city = city_opt.expect("cISC4City (the original does not check)");
        city.set_mayor_name(&self.rz(MAYOR_NAME));
        let name = self.rz(CITY_NAME);
        city.set_city_name(&name);
        city.set_difficulty_level(City_DifficultyLevel(self.data.borrow().difficulty_level.cast_unsigned()));
        let mut path = EngineString::new();
        ::av_lib::load_save_help_extra::create_save_path_for_city(&name, 0, &mut path);
        city.set_city_save_file_path(&path);
        let (w, h) = {
            let d = self.data.borrow();
            (d.size_x.wrapping_shl(10), d.size_y.wrapping_shl(10))
        };
        city.set_size(w.to_f32_lossy(), h.to_f32_lossy());
    }
    /// Refreshes the cache from the city: names, difficulty, save path, serial number and established state.
    /// Updates the mayor rating, the twelve tax rates, connections and commodity statistics, the tutorial GUID (if it is still -1), population and workforce (residential, if present), and the population summary.
    /// Commercial jobs are computed per building-type group as (int)(population × sum of three rate factors), summed as integers. Industrial jobs are computed the same way over their four groups.
    /// Records the airport (0) and seaport (1) points of interest as the centres of livable lots.
    fn update_city_cache_from_city(&self, city_opt: Option<&Rc<dyn CityInterface>>) {
        let city = city_opt.expect("cISC4City (the original does not check)");
        {
            let mut s = EngineString::new();
            city.get_mayor_name(&mut s);
            self.set_string(MAYOR_NAME, s.as_str());
            let mut s = EngineString::new();
            city.get_city_name(&mut s);
            self.set_string(CITY_NAME, s.as_str());
            let diff = city.get_difficulty_level();
            self.data.borrow_mut().difficulty_level = diff;
            let mut s = EngineString::new();
            city.get_city_save_file_path(&mut s);
            self.data.borrow_mut().save_file_path = s.as_str().to_string();
        }
        self.set_city_serial_number(city.get_city_serial_number().cast_unsigned());
        self.set_established(city.get_established());
        let aura = city.get_aura_simulator().expect("GetAuraSimulator (the original does not check)");
        let rating = aura.get_mayor_rating().trunc::<i8>();
        self.data.borrow_mut().mayor_rating = rating;
        let budget = city.get_budget_simulator().expect("GetBudgetSimulator (the original does not check)");
        for i in 0..12 {
            let r = budget.get_tax_rate(i.trunc::<i32>());
            self.data.borrow_mut().tax_rates[i] = r;
        }
        let ns = city.get_neighbors_simulator().expect("GetNeighborsSimulator (the original does not check)");
        let mut conns = std::mem::take(&mut *self.connections.borrow_mut());
        ns.get_all_connections(&mut conns);
        *self.connections.borrow_mut() = conns;
        ns.update_commodity_stats(Some(city));
        if let Some(tut) = city.get_tutorial_system()
            && self.data.borrow().tutorial_guid == -1
        {
            let g = tut.get_tutorial_guid();
            self.data.borrow_mut().tutorial_guid = g;
        }
        if let Some(res) = city.get_residential_simulator() {
            let p = res.get_population();
            self.data.borrow_mut().population = p;
            let w = res.get_global_workforce_percent();
            self.data.borrow_mut().workforce_percentage = w;
        }
        let demand = city.get_demand_simulator().expect("GetDemandSimulator (the original does not check)");
        let mut m = std::mem::take(&mut self.data.borrow_mut().population_by_type);
        demand.get_local_population_summary(&mut m);
        self.data.borrow_mut().population_by_type = m;
        let mut l72 = [0f32; 4];
        let mut jobs = |types: &[u32]| -> i32 {
            let mut acc = 0i32;
            for t in types {
                demand.calculate_jobs_per_unit_of_demand(&mut l72, *t, 0);
                let f = l72[1] + l72[2] + l72[3];
                let pop = self.get_population_by_type(*t);
                acc = cvtt(pop.to_f32_lossy() * f).wrapping_add(acc);
            }
            acc
        };
        let c = jobs(&[0x3111, 0x3121, 0x3131, 0x3321, 0x3331]);
        self.data.borrow_mut().commercial_jobs = c;
        let i = jobs(&[0x4101, 0x4201, 0x4301, 0x4401]);
        self.data.borrow_mut().industrial_jobs = i;
        self.data.borrow_mut().points_of_interest.clear();
        let poi = |key: RegionalCity_PointOfInterestType, lots: Vec<Rc<dyn LotInterface>>| {
            self.data.borrow_mut().points_of_interest.entry(key).or_default();
            for lot in lots {
                if lot.is_in_livable_state() {
                    let mut c = [0f32; 3];
                    lot.get_center(&mut c);
                    self.data
                        .borrow_mut()
                        .points_of_interest
                        .get_mut(&key)
                        .unwrap()
                        .push(RegionalCity_PointOfInterest { x: c[0], y: c[1], z: c[2] });
                }
            }
        };
        self.data.borrow_mut().points_of_interest.entry(RegionalCity_PointOfInterestType::AIRPORT).or_default();
        let mut lots = Vec::new();
        ctx().airport_developer().get_all_port_lots(&mut lots);
        poi(RegionalCity_PointOfInterestType::AIRPORT, lots);
        self.data.borrow_mut().points_of_interest.entry(RegionalCity_PointOfInterestType::SEAPORT).or_default();
        let mut lots = Vec::new();
        ctx().seaport_developer().get_all_port_lots(&mut lots);
        poi(RegionalCity_PointOfInterestType::SEAPORT, lots);
    }
    /// Returns the city serial number.
    fn get_city_serial_number(&self) -> i32 {
        self.data.borrow().city_serial_number.cast_signed()
    }
    /// Sets the city serial number.
    fn set_city_serial_number(&self, serial_number: u32) {
        self.data.borrow_mut().city_serial_number = serial_number;
    }
    /// Returns the original language and country codes.
    /// Always returns true.
    fn get_original_language_and_country(&self, out_language: &mut i32, out_country: &mut i32) -> bool {
        let d = self.data.borrow();
        *out_language = d.original_language;
        *out_country = d.original_country;
        true
    }
    /// Returns the last language and country codes.
    /// Always returns true.
    fn get_last_language_and_country(&self, out_language: &mut i32, out_country: &mut i32) -> bool {
        let d = self.data.borrow();
        *out_language = d.last_language;
        *out_country = d.last_country;
        true
    }
    /// Writes the save file path into the output string.
    fn get_city_save_file_path(&self, out_path: &mut EngineString) {
        *out_path = EngineString::from_str(&self.data.borrow().save_file_path);
    }
    /// Sets the save file path.
    fn set_city_save_file_path(&self, path: &EngineString) {
        self.data.borrow_mut().save_file_path = path.as_str().to_string();
    }
    /// Writes the city name into the output string.
    fn get_city_name(&self, out_name: &mut EngineString) {
        *out_name = self.rz(CITY_NAME);
    }
    /// Sets the city name.
    fn set_city_name(&self, name: &EngineString) {
        self.set_string(CITY_NAME, name.as_str());
    }
    /// Writes the mayor name into the output string.
    fn get_mayor_name(&self, out_name: &mut EngineString) {
        *out_name = self.rz(MAYOR_NAME);
    }
    /// Sets the mayor name.
    fn set_mayor_name(&self, name: &EngineString) {
        self.set_string(MAYOR_NAME, name.as_str());
    }
    /// Writes the utility advisor name into the output string.
    fn get_utility_advisor_name(&self, out_name: &mut EngineString) {
        *out_name = self.rz(UTILITY_ADVISOR_NAME);
    }
    /// Sets the utility advisor name.
    fn set_utility_advisor_name(&self, name: &EngineString) {
        self.set_string(UTILITY_ADVISOR_NAME, name.as_str());
    }
    /// Writes the city description into the output string.
    fn get_city_description(&self, out_description: &mut EngineString) {
        *out_description = self.rz(CITY_DESCRIPTION);
    }
    /// Sets the city description.
    fn set_city_description(&self, description: &EngineString) {
        self.set_string(CITY_DESCRIPTION, description.as_str());
    }
    /// Returns the birth date.
    fn get_birth_date(&self) -> i32 {
        self.data.borrow().birth_date.cast_signed()
    }
    /// Stores the city's birth date as a u32.
    fn set_birth_date(&self, birth_date: u32) {
        self.data.borrow_mut().birth_date = birth_date;
    }
    /// Returns true when the city has been established.
    fn get_established(&self) -> bool {
        self.data.borrow().established != 0
    }
    /// Sets the established flag, stored as a single byte.
    fn set_established(&self, established: bool) {
        self.data.borrow_mut().established = u8::from(established);
    }
    /// Writes the world position into the two out parameters as floats.
    fn get_world_position(&self, out_x: &mut f32, out_z: &mut f32) {
        let d = self.data.borrow();
        *out_x = d.world_position_x;
        *out_z = d.world_position_z;
    }
    /// Stores the world position as two floats.
    fn set_world_position(&self, x: f32, z: f32) {
        let mut d = self.data.borrow_mut();
        d.world_position_x = x;
        d.world_position_z = z;
    }
    /// Returns the world base elevation.
    fn get_world_base_elevation(&self) -> f32 {
        self.data.borrow().world_base_elevation
    }
    /// Sets the world base elevation.
    fn set_world_base_elevation(&self, elevation: f32) {
        self.data.borrow_mut().world_base_elevation = elevation;
    }
    /// Returns 1 when the second world position component is positive, otherwise 2.
    fn get_world_hemisphere(&self) -> i32 {
        if self.data.borrow().world_position_z > 0.0 { 1 } else { 2 }
    }
    /// Returns the city's budget.
    fn get_budget(&self) -> f64 {
        self.data.borrow().budget
    }
    /// Sets the city's budget.
    fn set_budget(&self, budget: f64) {
        self.data.borrow_mut().budget = budget;
    }
    /// Returns the city's income.
    fn get_income(&self) -> f64 {
        self.data.borrow().income
    }
    /// Sets the city's income.
    fn set_income(&self, income: f64) {
        self.data.borrow_mut().income = income;
    }
    /// Returns the exported amount for the given commodity.
    fn get_exported(&self, commodity_index: i32) -> f64 {
        self.commodity(commodity_index, |c| c.exported)
    }
    /// Sets the exported amount for the given commodity; negative values are stored as 0.
    fn set_exported(&self, commodity_index: i32, exported_amount: f64) {
        let v = non_negative(exported_amount);
        self.commodity(commodity_index, |c| c.exported = v);
    }
    /// Returns the imported amount for the given commodity.
    fn get_imported(&self, commodity_index: i32) -> f64 {
        self.commodity(commodity_index, |c| c.imported)
    }
    /// Sets the imported amount for the given commodity; negative values are stored as 0.
    fn set_imported(&self, commodity_index: i32, imported_amount: f64) {
        let v = non_negative(imported_amount);
        self.commodity(commodity_index, |c| c.imported = v);
    }
    /// Returns the produced amount for the given commodity.
    fn get_produced(&self, commodity_index: i32) -> f64 {
        self.commodity(commodity_index, |c| c.produced)
    }
    /// Sets the produced amount for the given commodity; negative values are stored as 0.
    fn set_produced(&self, commodity_index: i32, produced_amount: f64) {
        let v = non_negative(produced_amount);
        self.commodity(commodity_index, |c| c.produced = v);
    }
    /// Returns the demanded amount for the given commodity.
    fn get_demanded(&self, commodity_index: i32) -> f64 {
        self.commodity(commodity_index, |c| c.demanded)
    }
    /// Sets the demanded amount for the given commodity; negative values are stored as 0.
    fn set_demanded(&self, commodity_index: i32, demanded_amount: f64) {
        let v = non_negative(demanded_amount);
        self.commodity(commodity_index, |c| c.demanded = v);
    }
    /// Returns the cost per unit for the given commodity.
    fn get_cost_per_unit(&self, commodity_index: i32) -> f64 {
        self.commodity(commodity_index, |c| c.cost_per_unit)
    }
    /// Sets the cost per unit for the given commodity; negative values are stored as 0.
    fn set_cost_per_unit(&self, commodity_index: i32, cost_amount: f64) {
        let v = non_negative(cost_amount);
        self.commodity(commodity_index, |c| c.cost_per_unit = v);
    }
    /// Returns the commodity balance: (produced + imported) - (demanded + exported).
    /// Reads imported, produced, exported and demanded through the stat accessors in that order.
    fn get_commodity_balance(&self, commodity_index: i32) -> f64 {
        let imp = self.get_imported(commodity_index);
        let a = self.get_produced(commodity_index) + imp;
        let exp = self.get_exported(commodity_index);
        let b = self.get_demanded(commodity_index) + exp;
        a - b
    }
    /// Returns the tutorial GUID.
    fn get_tutorial_guid(&self) -> i32 {
        self.data.borrow().tutorial_guid
    }
    /// Sets the tutorial GUID.
    fn set_tutorial_guid(&self, guid: i32) {
        self.data.borrow_mut().tutorial_guid = guid;
    }
    /// Returns true when the tutorial GUID is set, i.e. not -1.
    fn is_tutorial(&self) -> bool {
        self.get_tutorial_guid() != -1
    }
    /// Runs local-deal extraction from the primary deal list into the secondary list, then clears flag 0x80 on every deal left in the primary list.
    fn update_local_deals(&self) -> bool {
        let mut src = std::mem::take(&mut *self.deals.borrow_mut());
        let mut dst = std::mem::take(&mut *self.local_deals.borrow_mut());
        self.extract_local_deals(&mut src, &mut dst, true);
        *self.deals.borrow_mut() = src;
        *self.local_deals.borrow_mut() = dst;
        let deals = self.deals.borrow().clone();
        for d in &deals {
            d.set_flags(0x80, false);
        }
        true
    }
    /// Clears the secondary deal list, extracts the given deals into it, then refreshes import and export totals; returns true.
    fn set_local_deals(&self, out_deals: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        self.local_deals.borrow_mut().clear();
        let mut dst = std::mem::take(&mut *self.local_deals.borrow_mut());
        self.extract_local_deals(out_deals, &mut dst, false);
        *self.local_deals.borrow_mut() = dst;
        RegionalCityInterface::update_import_export(self);
        true
    }
    /// Assigns the secondary deal list to the given list.
    fn get_local_deals(&self, out_list: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        *out_list = self.local_deals.borrow().clone();
        true
    }
    /// Resets imported and exported amounts to 0 for commodities 1, 2 and 3, then recomputes import and export totals from both deal lists; returns true.
    fn update_import_export(&self) -> bool {
        for k in 1..=3 {
            self.set_imported(k, 0.0);
            self.set_exported(k, 0.0);
        }
        let deals = self.deals.borrow().clone();
        for d in &deals {
            self.update_import_export_deal(&**d);
        }
        let local = self.local_deals.borrow().clone();
        for d in &local {
            self.update_import_export_deal(&**d);
        }
        true
    }
    /// Assigns the points of interest of the given type to the vector when that type exists; otherwise leaves the vector unchanged.
    fn get_points_of_interest(
        &self,
        interest_type: RegionalCity_PointOfInterestType,
        out_interests: &mut Vec<RegionalCity_PointOfInterest>,
    ) {
        if let Some(v) = self.data.borrow().points_of_interest.get(&interest_type) {
            *out_interests = v.clone();
        }
    }
}

/// Exercises symmetric connection creation using generated fakes.
#[cfg(test)]
mod tests_symmetric_connections;

#[cfg(test)]
mod tests_a4_new_city_preferences {
    //! Covers preference setup and city cache updates on the interface record.
    use super::*;

    #[test]
    fn setup_preferences_copies_names_and_difficulty() {
        let c = RegionalCity::new();
        c.set_string(CITY_NAME, "Old Town");
        c.set_string(MAYOR_NAME, "Mayor A");
        c.data.borrow_mut().difficulty_level = 2;
        let mut p = NewCityPrefs::default();
        RegionalCityInterface::setup_preferences(&*c, &mut p);
        assert_eq!(p, NewCityPrefs::new("Old Town", "Mayor A", 2));
    }

    #[test]
    fn update_city_cache_from_preferences_renames_the_save() {
        let c = RegionalCity::new();
        c.data.borrow_mut().save_file_path = "/r/Region/Old Town.sc4".into();
        let mut p = NewCityPrefs::new("New Town", "Mayor B", 1);
        RegionalCityInterface::update_city_cache_from_preferences(&*c, &mut p);
        let d = c.data.borrow();
        assert_eq!(d.strings[CITY_NAME], "New Town");
        assert_eq!(d.strings[MAYOR_NAME], "Mayor B");
        assert_eq!(d.difficulty_level, 1);
        assert_eq!(d.save_file_path, "/r/Region/New Town.sc4");
        assert_eq!(p, NewCityPrefs::new("New Town", "Mayor B", 1), "the record is only read");
    }
}

/// Read and Write handle the city's fields in the same order.
#[cfg(test)]
pub(crate) mod tests_read;

#[cfg(test)]
mod tests_corrupt_read;

#[cfg(test)]
mod tests_metadata;
