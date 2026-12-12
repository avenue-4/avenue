//! Memory management of the services and demands is left to `Rc`, so there is no explicit reference counting here.
//! Lists are `Vec`s with the front at index 0. The economy-link map is a `BTreeMap` of `Vec`s kept in insertion order, which gives the same iteration order.
//! Dereferencing a null pointer that is not checked (an unchecked service, or a link to a missing demand) panics.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
#[cfg(test)]
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_u32_checked};
use ::av_res::exemplar_cache::{TYPE_EXEMPLAR, sp_rm_slots};
use av_iface::*;
use framework::libcxx::ByAddress;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Comparator for the export ordering. It holds a map from city reference to an f32 value.
pub struct CompareCitiesForExport {
    pub city_values: BTreeMap<ByAddress<Rc<dyn RegionalCityInterface>>, f32>,
}

impl Clone for CompareCitiesForExport {
    /// Copies every (city, value) pair in order into an empty map, giving an identical map.
    fn clone(&self) -> Self {
        let mut m = BTreeMap::new();
        for (k, v) in &self.city_values {
            m.entry(ByAddress(k.0.clone())).or_insert(*v);
        }
        Self { city_values: m }
    }
}

/// Header constants are kept once, where their types live.
/// The three effect maps are empty statics, built empty in Rust, so there is nothing to run at startup.
pub fn global_init() {}

// ---------------------------------------------------------------------------------------------
// Constants (all from the machine code of the functions that use them)
// ---------------------------------------------------------------------------------------------

/// Interface ID for the message-target-2 interface, matched when a query asks for it.
pub const IID_IGZ_MESSAGE_TARGET2_QI: u32 = 0x4522_94aa;
/// Interface ID for the serializable interface, matched when a query asks for it.
pub const IID_IGZ_SERIALIZABLE_QI: u32 = 0xe4fd_a3d4;
/// Class ID of the demand class, used to create new demands.
pub const CLSID_DEMAND: u32 = 0x8990_c12d;
/// The exemplar property with the exemplar type (`InitDynamicDataFromExemplar`: GetPropertyValue(16)).
pub const PROP_EXEMPLAR_TYPE: u32 = 0x10;
/// The exemplar type of a demand exemplar (`InitDynamicDataFromExemplar`: `== 3`).
pub const EXEMPLAR_TYPE_DEMAND: u32 = 3;
/// Property giving the interface requested for a new demand. Defaults to `DemandInterface`.
pub const PROP_DEMAND_IID: u32 = 0x11;
/// Property giving the demand's id. Defaults to the exemplar instance.
pub const PROP_DEMAND_ID: u32 = 0x21;
/// `CreateDemandFromExemplar`: `SetSupplyValue` / `SetDemandValue` (only for a new demand or when
/// `loaded_from_save` is clear), `SetActiveDemandMin` / `SetActiveDemandMax`, all `int` properties.
pub const PROP_SUPPLY: u32 = 0x47bb_3f20;
pub const PROP_DEMAND: u32 = 0x47bb_3f21;
pub const PROP_ACTIVE_MIN: u32 = 0x47bb_3f10;
pub const PROP_ACTIVE_MAX: u32 = 0x47bb_3f11;
/// Property giving the region use (a u8), applied to the new demand.
pub const PROP_REGION_USE: u32 = 0x47bb_3f60;
/// The economy link kinds: the exemplar property each link comes from, and what `DoDemandIndexLinks`
/// does with it. Pairs (target, percent): new supply to the target's supply, new supply to its
/// demand, new demand to its demand. Single targets: the demand cap, and the sum link.
pub const LINK_NEW_SUPPLY_TO_SUPPLY: u32 = 0x47bb_3f31;
pub const LINK_NEW_SUPPLY_TO_DEMAND: u32 = 0x47bb_3f30;
pub const LINK_NEW_DEMAND_TO_DEMAND: u32 = 0x47bb_3f32;
pub const LINK_DEMAND_CAP: u32 = 0x47bb_3f41;
pub const LINK_SUM: u32 = 0x47bb_3f50;
/// The agent effect properties `AddToAgentEffectMap` reads: (demand, value) pairs and the optional
/// float values that replace the second of each pair.
pub const PROP_AGENT_EFFECT_F18: u32 = 0x2781_2841;
pub const PROP_AGENT_EFFECT_F18_FLOATS: u32 = 0x2781_2843;
pub const PROP_AGENT_EFFECT_F14: u32 = 0x2781_2840;
pub const PROP_AGENT_EFFECT_F14_FLOATS: u32 = 0x2781_2842;
/// The I-HT Cap demand (demand exemplar 0x4c00 "I-HT Cap", `SimCity_1.dat`): the demand the legacy transient cap
/// relief of [`DemandSimulator::set_transient_cap_relief`] lands on.
pub const DEMAND_IHT_CAP: u32 = 0x4c00;
/// The tuning exemplar (`ReadSimulatorTunableValues`: l136 = 0xe7e2c2db6534284a, 0x4a1f3ce6).
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0x4a1f_3ce6 };
/// The tuning properties, in the order `ReadSimulatorTunableValues` reads them.
pub const PROP_CURVE_138: u32 = 0x4a1f_38b5;
pub const PROP_CURVE_140: u32 = 0x4a1f_38b6;
pub const PROP_F148: u32 = 0x4a1f_38b7;
pub const PROP_F150: u32 = 0x4a1f_38c5;
pub const PROP_F168: u32 = 0x4a1f_38c6;
pub const PROP_F16C: u32 = 0x4a1f_38c7;
pub const PROP_F170: u32 = 0x4a1f_38c8;
pub const PROP_F174: u32 = 0x4a1f_38c9;
pub const PROP_F178: u32 = 0x4a1f_38ca;
pub const PROP_FC8: u32 = 0x8a63_f2a1;
/// The census keys that the census reset sets to 0, in order.
pub const CENSUS_KEYS: [u32; 24] = [
    0x2111, 0x2112, 0x2113, 0x2114, 0x2121, 0x2122, 0x2123, 0x2124, 0x2131, 0x2132, 0x2133, 0x2134, 0x1011, 0x1021,
    0x1031, 0x3111, 0x3121, 0x3131, 0x3321, 0x3331, 0x4101, 0x4201, 0x4301, 0x4401,
];
/// The history series whose queue length is set to 1 at init, in order.
pub const HISTORY_IDS: [u32; 12] = [
    0x2a67_a399,
    0xaa67_a3a0,
    0x8a67_a3a4,
    0x0a67_a3a9,
    0xaa67_a3ad,
    0xca67_a3b2,
    0xaa67_a3b7,
    0x2a67_a3bc,
    0xea67_a3bf,
    0x0a67_a3c4,
    0xea67_a3c8,
    0x8a67_a3cc,
];
/// Notifications subscribed to at init and dropped at shutdown, in order.
pub const NOTIFICATIONS: Subscriptions = subscriptions![
    msg::LotStateChanged,
    msg::ConnectionCreated,
    msg::ConnectionDeleted,
    msg::TutorialRestart,
    msg::ReloadTunables
];
/// The simulator phases Init registers the agent for (`AddAgent` 0, 4, 6, 10, priority 2).
pub const AGENT_PHASES: [i32; 4] = [0, 4, 6, 10];

// ---------------------------------------------------------------------------------------------
// Nested types
// ---------------------------------------------------------------------------------------------

/// Value of one economy-link multimap entry; `CreateDemandFromExemplar` fills in the key and the link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EconomyLink {
    /// An identifier made from linkCount + 10000/20000/30000/40000/50000 (per kind).
    pub link_id: i32,
    /// The demand the link starts from (the map key too).
    pub source: u32,
    /// The demand it acts on.
    pub target: u32,
    /// Which type of link this is (the exemplar property: `LINK_*`).
    pub kind: u32,
    /// Percent * 0.01f, or 1.0f for the cap and sum links.
    pub factor: f32,
}

/// One agent effect entry: a demand id followed by two f32 values, stored as their bit patterns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgentEffect {
    pub demand: u32,
    /// Filled from `PROP_AGENT_EFFECT_F14` (the second loop), 0 in the first.
    pub supply_effect: f32,
    /// Filled from `PROP_AGENT_EFFECT_F18` (the first loop), 0 in the second.
    pub demand_effect: f32,
}

/// Element of the ordinance effect map. Nothing populates that map (init and shutdown only clear it), so no fields are known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrdEffect;

/// The 32-byte cell-scan object: four ints (0, 0, 0, 1), then a cell rectangle (0, 0, `CellCountX` - 1, `CellCountZ` - 1), each clamped at zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellScan {
    pub state_flags: i32,
    pub x: i32,
    pub z: i32,
    pub step: i32,
    pub min_x: i32,
    pub min_z: i32,
    pub max_x: i32,
    pub max_z: i32,
}

thread_local! {
    /// Records whether static initialization has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    /// Agent effects per building type.
    static AGENT_EFFECT_MAP: RefCell<BTreeMap<u32, Vec<AgentEffect>>> = const { RefCell::new(BTreeMap::new()) };
    /// Connection effects, keyed by u32 id.
    static CONNECTION_EFFECT_MAP: RefCell<BTreeMap<u32, Vec<AgentEffect>>> = const { RefCell::new(BTreeMap::new()) };
}

/// mAgentEffectMap, for the other functions of the class.
pub fn with_agent_effect_map<R>(f: impl FnOnce(&mut BTreeMap<u32, Vec<AgentEffect>>) -> R) -> R {
    AGENT_EFFECT_MAP.with(|m| f(&mut m.borrow_mut()))
}

/// mConnectionEffectMap, for the other functions of the class.
pub fn with_connection_effect_map<R>(f: impl FnOnce(&mut BTreeMap<u32, Vec<AgentEffect>>) -> R) -> R {
    CONNECTION_EFFECT_MAP.with(|m| f(&mut m.borrow_mut()))
}

/// mOrdinanceEffectMap, for the other functions of the class.
pub fn with_ordinance_effect_map<R>(f: impl FnOnce(&mut BTreeMap<u32, Vec<OrdEffect>>) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.ordinance_effect_map.borrow_mut()))
}

/// `static int linkCount` of `CreateDemandFromExemplar` (for tests and the other fichas).
pub fn link_count() -> i32 {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.link_count))
}

pub fn set_link_count(v: i32) {
    THREAD_STATE.with(|tls| tls.link_count.set(v));
}

fn same<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets the resource for the key as an exemplar (`get_resource` with `ISCResExemplar`), and its
/// property-holder view.
fn exemplar_holder(key: &PersistResourceKey) -> Option<Rc<dyn PropertyHolderInterface>> {
    let rm = sp_rm_slots().expect("SL::spRM (the original does not check)");
    let ex = rm.get_resource(key, IID_ISC_RES_EXEMPLAR)?.role::<dyn ResExemplarInterface>()?;
    Some(ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder"))
}

// ---------------------------------------------------------------------------------------------
// cSCPropertyHelp::GetPropertyValue overloads (Lib), as this file calls them
// ---------------------------------------------------------------------------------------------

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_u8;

use av_iface::get_property_value as prop_f32;

/// Largest number of zero-padded entries a property read may add beyond the values actually stored.
const MAX_PROPERTY_PAD: usize = 64;

/// Largest entry count accepted for the demand and census lists of a save.
const MAX_SAVED_ENTRIES: u32 = 0x10000;

/// Fills `out` with the property's u32 values, resized to its count; returns true.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let mut values = var.uint32_values();
    // A count with no stored values reads as zeros; an absurd count is capped so a corrupt header cannot exhaust memory.
    let n = (var.get_count() as usize).min(values.len().max(MAX_PROPERTY_PAD));
    values.resize(n, 0);
    *out = values;
    true
}

/// Float counterpart of `prop_u32s`: fills `out` with the property's f32 values; returns true.
fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let mut values = var.float32_values();
    // A count with no stored values reads as zeros; an absurd count is capped so a corrupt header cannot exhaust memory.
    let n = (var.get_count() as usize).min(values.len().max(MAX_PROPERTY_PAD));
    values.resize(n, 0.0);
    *out = values;
    true
}

/// The inline array reads of this file: looking up the property, reading its value, reading the
/// u32 values, and counting them. `None` without the property; the values copied.
fn ref_u32_array(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<u32>> {
    let p = h.get_property(id)?;
    let var = p.get_property_value();
    Some(var.uint32_values())
}

/// `AddToAgentEffectMap`'s float array: looking up the property, reading its value, reading the
/// float values, and counting them (the count result unused). `None` without the property or with a
/// null array (the original tests the pointer); the values copied as their bits, with the count.
fn ref_f32_array(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<u32>> {
    let p = h.get_property(id)?;
    let var = p.get_property_value();
    Some(var.float32_values().iter().map(|f| f.to_bits()).collect())
}

// ---------------------------------------------------------------------------------------------
// DemandSimulator
// ---------------------------------------------------------------------------------------------

/// Reads a 32-bit float, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_f32_checked(s: &dyn IStream) -> Result<f32, LoadError> {
    let mut v = 0f32;
    if s.get_float32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Plain-data core of [`DemandSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct DemandState {
    /// Set by Read (the city came from a save); Init and `CreateDemandFromExemplar` test it.
    pub loaded_from_save: u8,
    /// Init done.
    pub initialized: u8,
    /// 3 from the constructor; Init: 3 when `loaded_from_save` is clear, else 0.
    pub idle_state: i32,
    /// The cell scan Init allocates.
    pub cell_scan: Option<Box<CellScan>>,
    /// A map of unsigned keys to float values.
    pub map_30: BTreeMap<u32, f32>,
    /// A map of unsigned keys to floats, the census (`ZeroCensusInfo`, Write).
    pub census: BTreeMap<u32, f32>,
    /// 12 ints (`ReadSimulatorTunableValues`: `PROP_FC8`, default 100 each).
    pub salary_weights: [u32; 12],
    /// Four floats (Write, Init zeroes them).
    pub economy_modifiers: [f32; 4],
    /// A response curve (`PROP_CURVE_138`).
    pub curve_138: Option<Box<ResponseCurve>>,
    /// A response curve (`PROP_CURVE_140`).
    pub curve_140: Option<Box<ResponseCurve>>,
    /// `PROP_F148`, default 90.
    pub history_days: u32,
    /// A list of 13 floats (`PROP_F150`).
    pub connection_weights: Vec<f32>,
    /// `PROP_F168`.. (defaults 1, 2, 20, 0.1, 20).
    pub airport_trip_factor: f32,
    pub seaport_trip_factor: f32,
    pub traffic_arrived_factor: f32,
    pub airport_trip_traffic_factor: f32,
    pub seaport_trip_utilization_factor: f32,
    /// Exists only in Avenue: the cap relief now included in each demand's supply, by demand id. Not saved
    /// ([`DemandSimulator::sync_transient_cap_relief`]).
    pub applied_cap_relief: BTreeMap<u32, f32>,
    /// Exists only in Avenue: the cap relief mods set, by (demand id, building type)
    /// ([`DemandSimulator::set_demand_cap_relief`]). Never saved; cleared when the city closes. Ordered, so each
    /// demand's sum is the same on every run.
    pub transient_cap_relief: BTreeMap<(u32, u32), f32>,
}

impl DemandState {
    /// The state a freshly constructed simulator starts with: a 3 and a 90 in its numeric fields, a zeroed 13-element vector, and the defaults 1, 2, 20, 0.1 and 20.0 (the last stored as its bit pattern).
    pub fn new() -> Self {
        Self {
            loaded_from_save: 0,
            initialized: 0,
            idle_state: 3,
            cell_scan: None,
            map_30: BTreeMap::new(),
            census: BTreeMap::new(),
            salary_weights: [0; 12],
            economy_modifiers: [0.0; 4],
            curve_138: None,
            curve_140: None,
            history_days: 90,
            connection_weights: vec![0.0; 13],
            airport_trip_factor: 1.0,
            seaport_trip_factor: 2.0,
            traffic_arrived_factor: 20.0,
            airport_trip_traffic_factor: 0.1,
            seaport_trip_utilization_factor: f32::from_bits(0x41a0_0000),
            applied_cap_relief: BTreeMap::new(),
            transient_cap_relief: BTreeMap::new(),
        }
    }
}

/// Members are in the original's order.
pub struct DemandSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<DemandSimulator>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The city service pointer.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server service pointer.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The building development simulator service pointer.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// The lot manager service pointer.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The neighbors simulator service pointer.
    pub neighbors_sim: RefCell<Option<Rc<dyn NeighborsSimulatorInterface>>>,
    /// The ordinance simulator service pointer.
    pub ordinance_sim: RefCell<Option<Rc<dyn OrdinanceSimulatorInterface>>>,
    /// The residential simulator service pointer.
    pub residential_sim: RefCell<Option<Rc<dyn ResidentialSimulatorInterface>>>,
    /// A map of unsigned keys to demand pointers.
    pub demands: RefCell<BTreeMap<u32, Rc<dyn DemandInterface>>>,
    /// A multimap of unsigned keys to economy links, by source demand. Read by other crates through this field,
    /// so it stays outside the state.
    pub links: RefCell<BTreeMap<u32, Vec<EconomyLink>>>,
    /// Every connected city of the last `ResetRegionalDemands`.
    pub all_connected_cities: RefCell<Vec<Rc<dyn RegionalCityInterface>>>,
    /// The cities returned by `GetConnectedCities`.
    pub connected_cities: RefCell<Vec<Rc<dyn RegionalCityInterface>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<DemandState>,
}

framework::concrete_slot!(DemandSimulator);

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

impl DemandSimulator {
    state_accessors! {
        loaded_from_save, set_loaded_from_save: u8;
        initialized, set_initialized: u8;
        idle_state, set_idle_state: i32;
        economy_modifiers, set_economy_modifiers: [f32; 4];
        history_days, set_history_days: u32;
        airport_trip_factor, set_airport_trip_factor: f32;
        seaport_trip_factor, set_seaport_trip_factor: f32;
        traffic_arrived_factor, set_traffic_arrived_factor: f32;
        airport_trip_traffic_factor, set_airport_trip_traffic_factor: f32;
        seaport_trip_utilization_factor, set_seaport_trip_utilization_factor: f32;
    }
}

impl DemandSimulator {
    /// Creates a simulator with empty pointers, flags and maps, a 3 and a 90 in its numeric fields, a zeroed 13-element vector, and the defaults 1, 2, 20, 0.1 and 20.0 (the last stored as its bit pattern).
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                ref_count: framework::refcount::RefCount::new(0),
                city: RefCell::new(None),
                ms2: RefCell::new(None),
                building_development_sim: RefCell::new(None),
                lot_manager: RefCell::new(None),
                neighbors_sim: RefCell::new(None),
                ordinance_sim: RefCell::new(None),
                residential_sim: RefCell::new(None),
                demands: RefCell::new(BTreeMap::new()),
                links: RefCell::new(BTreeMap::new()),
                all_connected_cities: RefCell::new(Vec::new()),
                connected_cities: RefCell::new(Vec::new()),
                st: RefCell::new(DemandState::new()),
            });
            DemandSimulator::publish_concrete(&rc);
            rc
        }
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Runs once: clears the three static maps and registers the shutdown callback with the engine. Returns true.
    pub fn static_init() -> bool {
        if STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        with_agent_effect_map(std::collections::BTreeMap::clear);
        with_connection_effect_map(std::collections::BTreeMap::clear);
        with_ordinance_effect_map(std::collections::BTreeMap::clear);
        let app = ctx().sc4();
        app.register_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
        true
    }

    /// If initialized, clears the flag and empties the three static maps. Returns true.
    pub fn static_shutdown() -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(false));
        with_agent_effect_map(std::collections::BTreeMap::clear);
        with_connection_effect_map(std::collections::BTreeMap::clear);
        with_ordinance_effect_map(std::collections::BTreeMap::clear);
        true
    }

    /// mbStaticInitialized (for tests).
    pub fn static_initialized() -> bool {
        STATIC_INITIALIZED.with(std::cell::Cell::get)
    }

    /// Creates a demand for `id`: fetches the demand class, initializes it, sets its id and queries the requested interface.
    /// If the interface query fails, the object is shut down, released and None is returned.
    /// Any existing demand under `id` is shut down, released and replaced by the new one. The returned pointer is the new demand.
    pub fn create_new_demand(&self, id: u32, iid: u32) -> Option<Rc<dyn DemandInterface>> {
        // COM()->GetClassObject(0x8990c12d, DemandInterface) (0x0797a4e8): no class, false.
        let demand: Rc<dyn DemandInterface> = ctx().create::<dyn DemandInterface>(0x8990_c12d)?;
        demand.init();
        demand.set_id(id);
        // The interface lookup (iid, out): on a hit its AddRef (Demand's count is behaviour: its
        // last Release runs Shutdown)
        if demand.clone().by_id(iid).is_none() {
            demand.shutdown();
            return None;
        }
        framework::refcount::add_ref(&*demand); // Takes an extra reference to the demand.
        let old = self.demands.borrow().get(&id).cloned();
        if let Some(old) = old {
            old.shutdown();
        }
        self.demands.borrow_mut().insert(id, demand.clone());
        Some(demand)
    }

    /// Sets each of the 24 census keys to zero, in [`CENSUS_KEYS`] order.
    pub fn zero_census_info(map: &mut BTreeMap<u32, f32>) {
        for k in CENSUS_KEYS {
            map.insert(k, 0.0);
        }
    }

    /// Creates or updates the demand described by a building exemplar's properties.
    /// The interface defaults to the demand interface and the id to `instance` (both overridable by properties). An existing demand under the id is reinitialized. Its supply and demand are only set when it was not already initialized; otherwise a new demand is created and the old one released. A failed creation panics.
    /// When present, supply and demand come from the int properties, and active demand min and max are set whenever present, all converted to f32.
    /// Economy links follow in order. Pairs of (target, percent) for the first three link properties use factor `percent * 0.01`. Targets for the last two use factor 1. Each link id is `linkCount + 10000 * n` for n in 1..=5, and `linkCount` grows by one per link.
    /// Last, region use is set from `PROP_REGION_USE` (0 when missing). An odd-length pair list is padded with 0 for the missing value.
    pub fn create_demand_from_exemplar(&self, instance: u32, holder: &dyn PropertyHolderInterface) {
        let mut iid = 0u32;
        if !prop_u32(holder, PROP_DEMAND_IID, &mut iid) {
            iid = IID_DEMAND;
        }
        let mut id = instance;
        prop_u32(holder, PROP_DEMAND_ID, &mut id);
        let existing = self.demands.borrow().get(&id).cloned();
        let (demand, keep_values) = if let Some(d) = existing {
            let loaded = self.loaded_from_save();
            d.init();
            (d, loaded != 0)
        } else {
            let d = self
                .create_new_demand(id, iid)
                .expect("CreateNewDemand failed: the original calls Release on the null pointer");
            (d, false)
        };
        if !keep_values {
            let mut v = 0i32;
            if prop_i32(holder, PROP_SUPPLY, &mut v) {
                demand.set_supply_value(v.to_f32_lossy());
            }
            let mut v = 0i32;
            if prop_i32(holder, PROP_DEMAND, &mut v) {
                demand.set_demand_value(v.to_f32_lossy());
            }
        }
        let mut v = 0i32;
        if prop_i32(holder, PROP_ACTIVE_MIN, &mut v) {
            demand.set_active_demand_min(v.to_f32_lossy());
        }
        let mut v = 0i32;
        if prop_i32(holder, PROP_ACTIVE_MAX, &mut v) {
            demand.set_active_demand_max(v.to_f32_lossy());
        }
        for (kind, base) in
            [(LINK_NEW_SUPPLY_TO_SUPPLY, 10000), (LINK_NEW_SUPPLY_TO_DEMAND, 20000), (LINK_NEW_DEMAND_TO_DEMAND, 30000)]
        {
            let Some(values) = ref_u32_array(holder, kind) else { continue };
            let mut i = 0usize;
            while i < values.len() {
                let target = values[i];
                let pct = values.get(i | 1).copied().unwrap_or(0);
                self.add_link(id, base, target, kind, pct.to_f32_lossy() * 0.01f32);
                i += 2;
            }
        }
        for (kind, base) in [(LINK_DEMAND_CAP, 40000), (LINK_SUM, 50000)] {
            let Some(values) = ref_u32_array(holder, kind) else { continue };
            for &target in &values {
                self.add_link(id, base, target, kind, 1.0);
            }
        }
        let mut region_use = 0u8;
        prop_u8(holder, PROP_REGION_USE, &mut region_use);
        demand.set_region_use(Demand_RegionUse(u32::from(region_use)));
    }

    /// One `multimap::insert` of `CreateDemandFromExemplar` (the upper bound of `source`, node of
    /// 56 bytes) and `++linkCount`.
    fn add_link(&self, source: u32, base: i32, target: u32, kind: u32, factor: f32) {
        let link_id = link_count().wrapping_add(base);
        self.links.borrow_mut().entry(source).or_default().push(EconomyLink { link_id, source, target, kind, factor });
        set_link_count(link_count().wrapping_add(1));
    }

    /// Exemplar callback used during init: each exemplar whose type property is 3 creates a demand using the key's instance.
    pub fn init_dynamic_data_from_exemplar(key: &PersistResourceKey, sim: &DemandSimulator) {
        let Some(holder) = exemplar_holder(key) else { return };
        let mut t = 0u32;
        if prop_u32(&*holder, PROP_EXEMPLAR_TYPE, &mut t) && t == EXEMPLAR_TYPE_DEMAND {
            sim.create_demand_from_exemplar(key.instance_id, &*holder);
        }
    }

    /// Builds agent effects for a building type from its exemplar's (demand, value) pairs. Only demands that exist are used.
    /// The first property gives entries {demand, 0, value}, then the second gives {demand, value, 0}. The value is the pair's u32 converted to f32, or, when a matching float property exists, that property's float at the pair's index (0 past its end).
    /// A non-empty list replaces the entry for the type.
    pub fn add_to_agent_effect_map(&self, building_type: u32, key: &PersistResourceKey) {
        let Some(holder) = exemplar_holder(key) else { return };
        let mut list: Vec<AgentEffect> = Vec::new();
        for (ids_prop, floats_prop, into_f18) in [
            (PROP_AGENT_EFFECT_F18, PROP_AGENT_EFFECT_F18_FLOATS, true),
            (PROP_AGENT_EFFECT_F14, PROP_AGENT_EFFECT_F14_FLOATS, false),
        ] {
            let Some(ids) = ref_u32_array(&*holder, ids_prop) else { continue };
            let floats = ref_f32_array(&*holder, floats_prop);
            let mut i = 0usize;
            while i < ids.len() {
                let demand = ids[i];
                let bits = match &floats {
                    None => (ids.get(i | 1).copied().unwrap_or(0).to_f32_lossy()).to_bits(),
                    Some(f) => f.get(i / 2).copied().unwrap_or(0),
                };
                if self.demands.borrow().contains_key(&demand) {
                    let value = f32::from_bits(bits);
                    list.push(if into_f18 {
                        AgentEffect { demand, supply_effect: 0.0, demand_effect: value }
                    } else {
                        AgentEffect { demand, supply_effect: value, demand_effect: 0.0 }
                    });
                }
                i += 2;
            }
        }
        if !list.is_empty() {
            with_agent_effect_map(|m| *m.entry(building_type).or_default() = list);
        }
    }

    /// Keeps the cap relief in each demand's supply equal to the sum mods set for it
    /// ([`Self::set_demand_cap_relief`]); none by default. The relief is not an agent effect: those are added when a
    /// lot is occupied and taken out when it is emptied, and the supply they change is saved with the city. Here the
    /// term is recomputed when a mod changes it and monthly, and left out of the save (`write`), so a save holds the
    /// original's supply and a load starts with no relief. A demand the city does not have is skipped until it has it.
    pub fn sync_transient_cap_relief(&self) {
        let (want, applied) = {
            let st = self.st.borrow();
            let mut want: BTreeMap<u32, f32> = BTreeMap::new();
            for (&(demand, _), &amount) in &st.transient_cap_relief {
                let sum = want.entry(demand).or_insert(0.0);
                *sum += amount;
            }
            (want, st.applied_cap_relief.clone())
        };
        let ids: std::collections::BTreeSet<u32> = want.keys().chain(applied.keys()).copied().collect();
        for id in ids {
            let target = want.get(&id).copied().unwrap_or(0.0);
            let current = applied.get(&id).copied().unwrap_or(0.0);
            if target == current {
                continue;
            }
            let Some(cap) = self.demands.borrow().get(&id).cloned() else { continue };
            // The relief lives in the stored supply (not the cycle's new supply), so a save can take it out exactly.
            cap.set_supply_value(cap.query_supply_value() + (target - current));
            let mut st = self.st.borrow_mut();
            if target == 0.0 {
                st.applied_cap_relief.remove(&id);
            } else {
                st.applied_cap_relief.insert(id, target);
            }
        }
    }

    /// Sets a mod's relief of the demand `demand` for `building_type` (its whole relief, not per building): the
    /// demand's supply holds the sum of every building type's relief of it, at once and after each month
    /// ([`Self::sync_transient_cap_relief`]). An amount of 0 (or one that is no number) removes the building type's
    /// relief. Never saved, and cleared when the city closes. Reached from the `SetDemandCapRelief` command.
    pub fn set_demand_cap_relief(&self, demand: u32, building_type: u32, amount: f32) {
        {
            let mut st = self.st.borrow_mut();
            if amount == 0.0 || !amount.is_finite() {
                st.transient_cap_relief.remove(&(demand, building_type));
            } else {
                st.transient_cap_relief.insert((demand, building_type), amount);
            }
        }
        self.sync_transient_cap_relief();
    }

    /// [`Self::set_demand_cap_relief`] of the I-HT cap ([`DEMAND_IHT_CAP`]). Legacy: reached from the
    /// `SetTransientCapRelief` command, which names no demand and is kept for guests built before
    /// `SetDemandCapRelief`.
    pub fn set_transient_cap_relief(&self, building_type: u32, amount: f32) {
        self.set_demand_cap_relief(DEMAND_IHT_CAP, building_type, amount);
    }

    /// Removes every mod's cap relief ([`Self::set_demand_cap_relief`]).
    pub fn clear_transient_cap_relief(&self) {
        self.st.borrow_mut().transient_cap_relief.clear();
        self.sync_transient_cap_relief();
    }

    /// The cap relief mods set, as (demand id, building type, amount), in that order.
    #[must_use]
    pub fn demand_cap_relief(&self) -> Vec<(u32, u32, f32)> {
        self.st.borrow().transient_cap_relief.iter().map(|(&(demand, ty), &amount)| (demand, ty, amount)).collect()
    }

    /// Reads tuning data. Every building type with a building key is passed to `add_to_agent_effect_map`, with the type list sized from the building development simulator.
    /// Then reads the tuning exemplar: two curves (created on demand, freed when their property is missing), a 90 value, 13 floats (zeros without the property), trailing fields with defaults, and 12 ints (100 each without the property). Missing array entries read as 0 past the end.
    pub fn read_simulator_tunable_values(&self) -> i32 {
        let bds = ctx().building_development_sim();
        let mut count = u32::MAX;
        bds.get_all_building_types(None, &mut count);
        let mut types = vec![0u32; count as usize];
        bds.get_all_building_types(Some(&mut types[..]), &mut count);
        for i in 0..count as usize {
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let t = types.get(i).copied().unwrap_or(0);
            if bds.get_building_key_from_type(t, &mut key) {
                self.add_to_agent_effect_map(t, &key);
            }
        }
        let Some(holder) = exemplar_holder(&TUNING_KEY) else { return 0 };
        for (prop, is_first) in [(PROP_CURVE_138, true), (PROP_CURVE_140, false)] {
            let property = holder.get_property(prop);
            let mut st = self.st.borrow_mut();
            let curve = if is_first { &mut st.curve_138 } else { &mut st.curve_140 };
            match property {
                None => *curve = None,
                Some(p) => {
                    curve
                        .get_or_insert_with(|| Box::new(ResponseCurve::new()))
                        .set_response_curve_data_from_property(Some(&*p));
                }
            }
        }
        let mut v = 90u32;
        prop_u32(&*holder, PROP_F148, &mut v);
        self.set_history_days(v);
        let mut floats = Vec::new();
        let found = prop_f32s(&*holder, PROP_F150, &mut floats);
        {
            let mut st = self.st.borrow_mut();
            let f150 = &mut st.connection_weights;
            for i in 0..13 {
                f150[i] = if found { floats.get(i).copied().unwrap_or(0.0) } else { 0.0 };
            }
        }
        let factor_props: [(u32, fn(&Self, f32), f32); 5] = [
            (PROP_F168, Self::set_airport_trip_factor, 1.0),
            (PROP_F16C, Self::set_seaport_trip_factor, 2.0),
            (PROP_F170, Self::set_traffic_arrived_factor, 20.0),
            (PROP_F174, Self::set_airport_trip_traffic_factor, f32::from_bits(0x3dcc_cccd)),
            (PROP_F178, Self::set_seaport_trip_utilization_factor, 20.0),
        ];
        for (prop, set, default) in factor_props {
            let mut v = default;
            prop_f32(&*holder, prop, &mut v);
            set(self, v);
        }
        let mut ints = Vec::new();
        let found = prop_u32s(&*holder, PROP_FC8, &mut ints);
        let mut st = self.st.borrow_mut();
        let fc8 = &mut st.salary_weights;
        for i in 0..12 {
            fc8[i] = if found { ints.get(i).copied().unwrap_or(0) } else { 100 };
        }
        0
    }

    /// Recomputes regional demand from neighbouring cities. Fetches all connected cities and the connected list from the neighbours simulator.
    /// For each demand with region use 1 or 2 whose regional twin (id + `0x1_0000`) exists, compares the old and new f32 population sums over the cities (skipping the local regional city). The difference is added to the twin's supply (use 1) or demand (use 2).
    /// With `reset`, the difference is taken against the current supply or demand plus the new values instead. The new list replaces the stored connected cities.
    pub fn reset_regional_demands(&self, reset: bool) {
        let neighbors =
            self.neighbors_sim.borrow().clone().expect("+0x80 spNeighborsSim (the original does not check)");
        let mut all_cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        neighbors.get_all_connected_cities(&mut all_cities, false);
        {
            let mut conn = self.connected_cities.borrow_mut();
            neighbors.get_connected_cities(&mut conn, false);
        }
        let own = ctx().sc4().get_regional_city();
        let is_own = |c: &Rc<dyn RegionalCityInterface>| own.as_ref().is_some_and(|o| same(c, o));
        let demands: Vec<(u32, Rc<dyn DemandInterface>)> =
            self.demands.borrow().iter().map(|(k, d)| (*k, d.clone())).collect();
        for (key, demand) in &demands {
            let region_use = demand.get_region_use().0;
            if region_use.wrapping_sub(1) >= 2 {
                continue;
            }
            let twin_id = (demand.get_id().cast_unsigned()).wrapping_add(0x1_0000);
            let Some(twin) = self.demands.borrow().get(&twin_id).cloned() else { continue };
            let mut old_sum = 0.0f32;
            let old_cities = self.all_connected_cities.borrow().clone();
            for c in &old_cities {
                if !is_own(c) {
                    old_sum += c.get_extrapolated_population(*key).to_f32_lossy();
                }
            }
            let mut new_sum = 0.0f32;
            for c in &all_cities {
                if !is_own(c) {
                    new_sum += c.get_extrapolated_population(*key).to_f32_lossy();
                }
            }
            let mut delta = new_sum - old_sum;
            if region_use == 1 {
                if reset {
                    let cur = twin.query_supply_value() + twin.query_new_supply();
                    delta = new_sum - cur;
                }
                twin.add_to_supply_value(delta);
            } else {
                if reset {
                    let cur = twin.query_demand_value() + twin.query_new_demand();
                    delta = new_sum - cur;
                }
                twin.add_to_demand_value(delta);
            }
        }
        *self.all_connected_cities.borrow_mut() = all_cities;
    }

    /// Repeats passes over the demands until a pass changes nothing; an empty map returns at once.
    /// For each demand, its links are applied in order to their targets. A missing target panics.
    /// Supply links add the source's new supply times the factor to the target's supply, and demand links add the source's new demand to the target's demand. Each applies only when the change exceeds 0.01 in magnitude.
    /// A cap link sets the target's demand cap to d / s when d < s, otherwise 1, where s is the source supply floored at 0.01 and d is the source demand floored at 0.
    /// A sum link adds the target's supply and demand together.
    /// Then the source's end-of-cycle runs. After a sum link, supply and demand are each adjusted toward the sum, when the change exceeds 0.01 in magnitude.
    pub fn do_demand_index_links(&self) {
        loop {
            if self.demands.borrow().is_empty() {
                return;
            }
            let mut done = true;
            let demands: Vec<(u32, Rc<dyn DemandInterface>)> =
                self.demands.borrow().iter().map(|(k, d)| (*k, d.clone())).collect();
            for (id, source) in &demands {
                let links = self.links.borrow().get(id).cloned().unwrap_or_default();
                let mut summed = false;
                let mut supply_sum = 0.0f32;
                let mut demand_sum = 0.0f32;
                for link in &links {
                    let Some(target) = self.demands.borrow().get(&link.target).cloned() else { continue };
                    match link.kind {
                        LINK_SUM => {
                            supply_sum += target.query_supply_value();
                            demand_sum += target.query_demand_value();
                            summed = true;
                        }
                        LINK_NEW_SUPPLY_TO_SUPPLY => {
                            let x = source.query_new_supply() * link.factor;
                            if x.abs() > 0.01f32 {
                                target.add_to_supply_value(x);
                                done = false;
                            }
                        }
                        LINK_NEW_DEMAND_TO_DEMAND | LINK_NEW_SUPPLY_TO_DEMAND => {
                            let v = if link.kind == LINK_NEW_DEMAND_TO_DEMAND {
                                source.query_new_demand()
                            } else {
                                source.query_new_supply()
                            };
                            let x = v * link.factor;
                            if x.abs() > 0.01f32 {
                                target.add_to_demand_value(x);
                                done = false;
                            }
                        }
                        LINK_DEMAND_CAP => {
                            let s = source.query_supply_value();
                            let d = source.query_demand_value();
                            let s = if 0.01f32 > s { 0.01f32 } else { s };
                            let d = if 0.0f32 > d { 0.0f32 } else { d };
                            let q = d / s;
                            let cap = if d < s { q } else { 1.0f32 };
                            target.set_demand_cap(&Percentage(cap));
                        }
                        _ => {}
                    }
                }
                source.end_of_cycle();
                if summed {
                    let ds = supply_sum - source.query_supply_value();
                    let dd = demand_sum - source.query_demand_value();
                    if ds.abs() > 0.01f32 {
                        source.add_to_supply_value(ds);
                        done = false;
                    }
                    if dd.abs() > 0.01f32 {
                        source.add_to_demand_value(dd);
                        done = false;
                    }
                }
            }
            if done {
                return;
            }
        }
    }
}

/// Shutdown callback handed to the engine during static init.
fn static_shutdown_callback(_: *mut c_void) -> bool {
    DemandSimulator::static_shutdown()
}

impl Drop for DemandSimulator {
    /// Nothing extra to do on drop: the vector, city lists and maps are freed by their own drops.
    fn drop(&mut self) {}
}

/// This IID of [`DemandSimulator`] exists only in Avenue; it is not in the original game.
/// Unlike the original game, Avenue reads the concrete class through this interface.
pub const IID_PORT_DEMAND_SIMULATOR: u32 = 0xffff_0db1;
impl framework::object::InterfaceId for DemandSimulator {
    const IID: u32 = IID_PORT_DEMAND_SIMULATOR;
}
framework::role_slot!(DemandSimulator);

impl Object for DemandSimulator {
    // Interface query, add-ref and release for the simulator's reference counting.
    // Add-ref increments the count and returns it. Release decrements and returns the count while it stays at 1 or more; otherwise it shuts down, frees the object and returns 0.
    framework::interfaces! { DemandSimulator [ref_count => DemandSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn DemandSimulatorInterface,
        struct DemandSimulator,
    } }
}

impl DemandSimulatorInterface for DemandSimulator {
    /// Initializes the simulator once.
    /// Runs static init, then passes every exemplar of each available resource type through `init_dynamic_data_from_exemplar` when a resource manager is present.
    /// Gets the city, creates the cell scan when missing and sets the phase to 3. If not already initialized, zeroes four fields and the census info.
    /// Fetches the lot, residential, building development, neighbours and ordinance simulators when absent. Reads tunables, resets regional demands, and sets 12 history queue lengths to 1.
    /// Registers the five notifications when the message system slot is empty. Adds the agent for phases 0, 4, 6 and 10 under "cSC4DemandSimulator" with 2.
    /// Marks the simulator initialized, runs `do_demand_index_links` and returns true.
    fn init(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        Self::static_init();
        if let Some(rm) = sp_rm_slots()
            && let Some(keys) = rm.get_available_resource_list_for_type(TYPE_EXEMPLAR)
        {
            for k in &keys {
                Self::init_dynamic_data_from_exemplar(k, self);
            }
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.st.borrow().cell_scan.is_none() {
            let city = self.city.borrow().clone().expect("+0x60");
            let cx = city.cell_count_x();
            let cz = city.cell_count_z();
            let scan = CellScan {
                state_flags: 0,
                x: 0,
                z: 0,
                step: 1,
                min_x: 0,
                min_z: 0,
                max_x: if cx <= 0 { 0 } else { cx - 1 },
                max_z: if cz <= 0 { 0 } else { cz - 1 },
            };
            self.st.borrow_mut().cell_scan = Some(Box::new(scan));
        }
        let loaded = self.loaded_from_save() != 0;
        self.set_idle_state(if loaded { 0 } else { 3 });
        if !loaded {
            self.set_economy_modifiers([0.0; 4]);
            Self::zero_census_info(&mut self.st.borrow_mut().census);
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = Some(ctx().lot_manager());
        }
        if self.residential_sim.borrow().is_none() {
            *self.residential_sim.borrow_mut() = Some(ctx().residential_sim());
        }
        if self.building_development_sim.borrow().is_none() {
            *self.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
        }
        if self.neighbors_sim.borrow().is_none() {
            *self.neighbors_sim.borrow_mut() = Some(ctx().neighbors_sim());
        }
        if self.ordinance_sim.borrow().is_none() {
            *self.ordinance_sim.borrow_mut() = Some(ctx().ordinance_sim());
        }
        self.read_simulator_tunable_values();
        self.reset_regional_demands(true);
        let hw = ctx().history_warehouse();
        for id in HISTORY_IDS {
            hw.set_history_data_queue_length(id, 1);
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 (the original does not check)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let t = self.as_target().expect("cSC4DemandSimulator outside its Rc");
            NOTIFICATIONS.add(&*ms2, &t);
        }
        let sim = ctx().simulator();
        let name = EngineString::from_str("cSC4DemandSimulator");
        let t = self.as_target();
        for phase in AGENT_PHASES {
            sim.add_agent(t.as_ref(), phase, &name, 2);
        }
        self.set_initialized(1);
        self.do_demand_index_links();
        true
    }

    /// Shuts down once initialized: clears the flag, removes this simulator's agent from the city's simulator, and removes the five notifications and releases the message system.
    /// Releases the services, shuts down and releases every demand and empties the map, and tears down the cell scan and the other state.
    /// The curve in the second slot is intentionally not freed; only one slot is cleared, so the other stays non-null and nothing dangles. Returns true.
    fn shutdown(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.set_initialized(0);
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            let t = self.as_target();
            sim.remove_agent_by_target(t.as_ref());
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2
            && let Some(t) = self.as_target()
        {
            NOTIFICATIONS.remove(&*ms2, &t);
        }
        *self.city.borrow_mut() = None;
        *self.building_development_sim.borrow_mut() = None;
        *self.residential_sim.borrow_mut() = None;
        *self.lot_manager.borrow_mut() = None;
        *self.neighbors_sim.borrow_mut() = None;
        *self.ordinance_sim.borrow_mut() = None;
        let demands: Vec<Rc<dyn DemandInterface>> = self.demands.borrow().values().cloned().collect();
        for d in &demands {
            d.shutdown();
        }
        self.demands.borrow_mut().clear();
        self.st.borrow_mut().applied_cap_relief.clear();
        self.st.borrow_mut().transient_cap_relief.clear();
        self.st.borrow_mut().cell_scan = None;
        self.st.borrow_mut().map_30.clear();
        self.st.borrow_mut().curve_138 = None;
        self.st.borrow_mut().census.clear();
        true
    }

    /// Returns [`SIMULATOR_TYPE_DEMAND`].
    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE_DEMAND.cast_signed()
    }

    /// Runs the init step first if the init flag is clear, then returns the demand stored under `a0 + a1`, or none.
    fn get_demand(&self, kind_id: u32, region_id: u32) -> Option<Rc<dyn DemandInterface>> {
        if self.initialized() == 0 {
            DemandSimulatorInterface::init(self);
        }
        self.demands.borrow().get(&region_id.wrapping_add(kind_id)).cloned()
    }

    /// Does nothing when the two percentages compare equal (NaN counts as not equal).
    /// Otherwise calls `AddAgentEffect` with `false` for the old value and with `true` for the new value.
    fn update_occupant_effects(&self, building_type: u32, old_percentage: &Percentage, new_percentage: &Percentage) {
        if old_percentage.0 == new_percentage.0 {
            return;
        }
        self.add_agent_effect(building_type, false, Percentage(old_percentage.0));
        self.add_agent_effect(building_type, true, Percentage(new_percentage.0));
    }

    /// Zeroes out[1..4], then reads the jobs-per-demand property from the exemplar identified by the type and group keys and instance `a1 + a2`.
    /// Each (key, value) pair whose key is `a2 + 0x2010`, `a2 + 0x2020` or `a2 + 0x2030` sets out[1], out[2] or out[3] to value / 100.0. out[0] is left alone.
    /// A dangling odd value is read as 0 rather than past the end of the array.
    fn calculate_jobs_per_unit_of_demand(&self, out_jobs: &mut [f32; 4], type_id: u32, demand_id: u32) {
        out_jobs[1] = 0.0;
        out_jobs[2] = 0.0;
        out_jobs[3] = 0.0;
        let key = PersistResourceKey {
            type_id: JOBS_KEY_TYPE,
            group_id: JOBS_KEY_GROUP,
            instance_id: type_id.wrapping_add(demand_id),
        };
        let rm = sp_rm_slots().expect("SL::spRM (the original does not check)");
        let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) else { return };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return };
        let Some(holder) = ex.as_isc_property_holder() else { return };
        let Some(values) = ref_u32_array(&*holder, PROP_JOBS_PER_DEMAND) else { return };
        let mut i = 0usize;
        while i < values.len() {
            let k = values[i];
            let v = values.get(i + 1).copied().unwrap_or(0);
            let slot = if k == demand_id.wrapping_add(0x2010) {
                Some(1)
            } else if k == demand_id.wrapping_add(0x2020) {
                Some(2)
            } else if k == demand_id.wrapping_add(0x2030) {
                Some(3)
            } else {
                None
            };
            if let Some(j) = slot {
                out_jobs[j] = v.to_f32_lossy() / 100.0f32;
            }
            i += 2;
        }
    }

    /// Returns 0 for demands 0x1011, 0x1021 and 0x1031.
    /// Otherwise computes the jobs-per-unit values for the demand and returns the supply value times the sum of the three rates, truncated to i64.
    /// A demand missing from the map panics.
    fn get_jobs_by_sensus(&self, demand_id: u32) -> i64 {
        let v = demand_id.wrapping_sub(0x1011);
        if v <= 32 && (0x1_0001_0001u64 >> v) & 1 != 0 {
            return 0;
        }
        let mut jobs = [0.0f32; 4];
        DemandSimulatorInterface::calculate_jobs_per_unit_of_demand(self, &mut jobs, demand_id, 0);
        let s = jobs[1] + jobs[2] + jobs[3];
        let supply = self.demand_at(demand_id).query_supply_value();
        cvtt64(supply * s)
    }

    /// Sums the supply values of demands 0x1001, 0x3001 and 0x4001 in f32, in that order, then passes the sum through the tax-rate response curve.
    fn get_neutral_tax_rate(&self) -> f32 {
        let r = self.demand_at(0x1001).query_supply_value();
        let c = self.demand_at(0x3001).query_supply_value();
        let i = self.demand_at(0x4001).query_supply_value();
        let st = self.st.borrow();
        let Some(curve) = st.curve_138.as_deref() else { return 0.0 };
        curve_output(curve, c + r + i)
    }

    /// Empties the map, then for each demand: if its region use is 1, stores its supply value (truncated to int) under its id; if it is 2, stores its demand value.
    fn get_local_population_summary(&self, out_population: &mut BTreeMap<u32, i32>) {
        out_population.clear();
        let demands: Vec<(u32, Rc<dyn DemandInterface>)> =
            self.demands.borrow().iter().map(|(k, d)| (*k, d.clone())).collect();
        for (k, d) in &demands {
            match d.get_region_use().0 {
                1 => {
                    out_population.insert(*k, cvtt(d.query_supply_value()));
                }
                2 => {
                    out_population.insert(*k, cvtt(d.query_demand_value()));
                }
                _ => {}
            }
        }
    }
}

impl DemandSimulator {
    /// The typed form of `read`: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        let mut version = 0u16;
        let version_read = s.get_uint16(&mut version);
        if version > 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        self.set_loaded_from_save(1);
        // A save holds no transient cap relief (`sync_transient_cap_relief`).
        self.st.borrow_mut().applied_cap_relief.clear();
        if !version_read {
            return Err(LoadError::StreamError);
        }
        if version != 2 {
            // Versions 0 and 1 carry four u32 values that nothing uses; they are read only to move past them.
            for _ in 0..4 {
                read_u32_checked(s)?;
            }
        }
        let mut modifiers = self.economy_modifiers();
        for m in &mut modifiers {
            *m = read_f32_checked(s)?;
        }
        self.set_economy_modifiers(modifiers);
        let count = read_bounded_count(s, MAX_SAVED_ENTRIES)?;
        for _ in 0..count {
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let id = read_u32_checked(s)?;
            let out: Option<Rc<dyn DemandInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            match out {
                Some(d) => {
                    self.demands.borrow_mut().insert(id, d);
                }
                None => {
                    self.demands.borrow_mut().remove(&id);
                }
            }
        }
        let count = read_bounded_count(s, MAX_SAVED_ENTRIES)?;
        for _ in 0..count {
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let key = read_u32_checked(s)?;
            let value = read_f32_checked(s)?;
            self.st.borrow_mut().census.insert(key, value);
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for DemandSimulator {
    /// Writes the simulator state and returns false on a stream error.
    /// Writes version 2, the four stored floats, the demand count and each (id, serialized demand), then the census count and each (key, float).
    /// Returns true when the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        if s.get_error() {
            return false;
        }
        s.set_uint16(2);
        for f in self.economy_modifiers() {
            s.set_float32(f);
        }
        let demands: Vec<(u32, Rc<dyn DemandInterface>)> =
            self.demands.borrow().iter().map(|(k, d)| (*k, d.clone())).collect();
        // The transient cap relief is left out of the save (`sync_transient_cap_relief`).
        let relief = self.st.borrow().applied_cap_relief.clone();
        let running: Vec<(Rc<dyn DemandInterface>, f32)> = relief
            .iter()
            .filter_map(|(id, &amount)| {
                let cap = self.demands.borrow().get(id).cloned()?;
                let supply = cap.query_supply_value();
                cap.set_supply_value(supply - amount);
                Some((cap, supply))
            })
            .collect();
        s.set_uint32(demands.len().trunc::<u32>());
        for (id, d) in &demands {
            s.set_uint32(*id);
            write_serializable_rc(s, Some(d));
        }
        for (cap, supply) in running {
            cap.set_supply_value(supply);
        }
        let census = self.st.borrow().census.clone();
        s.set_uint32(census.len().trunc::<u32>());
        for (k, v) in &census {
            s.set_uint32(*k);
            s.set_float32(*v);
        }
        !s.get_error()
    }

    /// Reads the simulator state. Returns false on a stream error or a version above 2. Sets the state field to 1.
    /// Versions 0 and 1 carry four u32 values that are skipped.
    /// Reads the four stored floats, the demand count and, for each demand, its id and serialized demand (without taking a new reference) into `map[id]`. The previous entry is replaced without being released.
    /// Reads the census count and each (key, float) into `census[key]`. Returns true when the stream has no error.
    /// A null demand read removes its id, since the map holds no nulls; a later use of that id panics.
    /// Read scratch values are reused between entries; the census value reuses the id slot, and the demand slot's scratch value is reset to 0 for each demand.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns [`CLSID_DEMAND_SIMULATOR`].
        return CLSID_DEMAND_SIMULATOR
    }
}

impl MessageTarget2Interface for DemandSimulator {
    /// Dispatches on the message type and always returns true.
    /// [`MSG_DAILY`]: `DoIdle(5)`, then `DoDailySimulation`.
    /// [`MSG_TUNABLES`]: `ReadSimulatorTunableValues`.
    /// [`MSG_SIM_BEGIN`]: `SimulatorBegin`.
    /// [`MSG_REGION_A`] and [`MSG_REGION_B`]: message data fields 1 to 3 are read but unused; then `ResetRegionalDemands(false)`.
    /// [`MSG_IDLE`]: `DoIdle` with message data field 3.
    /// [`MSG_MONTHLY`]: `DoMonthlySimulation`.
    /// [`MSG_LINKS`]: `DoDemandIndexLinks`, twice.
    /// [`MSG_OCCUPANCY`]: [`DemandSimulator::occupancy_changed`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::Daily(_) => {
                self.do_idle(5);
                self.do_daily_simulation();
            }
            msg::ReloadTunables(_) => {
                self.read_simulator_tunable_values();
            }
            msg::IntervalBase(_) => self.simulator_begin(),
            msg::ConnectionCreated(_) | msg::ConnectionDeleted(_) => {
                let _ = (msg.get_data(1), msg.get_data(2), msg.get_data(3));
                self.reset_regional_demands(false);
            }
            msg::Idle(_) => {
                if let Some(m) = <msg::Idle as MessageId>::take(msg::AsMessage2::as_message2(msg)) {
                    self.do_idle(m.budget_ms);
                }
            }
            msg::GraphsView(_) => self.do_monthly_simulation(),
            msg::TutorialRestart(_) => {
                self.do_demand_index_links();
                self.do_demand_index_links();
            }
            msg::LotStateChanged(_) => self.occupancy_changed(msg),
            _ => {}
        });
        true
    }
}

// The timer started and destroyed in `DoIdle` is never read, but starting it reads the clock.
// The dynamic limit timer's budget is the milliseconds times the limit timer's shared milliseconds-to-cycles coefficient, in `mach_absolute_time` units. It only changes where a `DoIdle` slice stops; the final census state is the same either way.
// `PerformCensus` returns nothing; `DoIdle` ignores any value left in the return register.

pub const SIMULATOR_TYPE_DEMAND: u32 = 0x2796_81d7;

/// Works through twelve blocks in order. Each block combines the history's min, max and average, the demand, the ordinance cumulative factor, and the nation's economy modifier for the block's demand type.
/// An extra float is added to the modifier for some blocks; for the others the nation's value is used alone.
pub const TAX_BLOCKS: [(u32, u32, u32, u32, Option<usize>); 12] = [
    (0xaaba_aa9f, 0x2_1010, 0x2a65_1010, 0x1010, None),
    (0xaaba_aaa0, 0x2_1020, 0x2a65_1020, 0x1020, None),
    (0xaaba_aaa1, 0x2_1030, 0x2a65_1030, 0x1030, None),
    (0xaaba_aaa2, 0x2_3110, 0x2a65_3110, 0x3110, None),
    (0xaaba_aaa3, 0x2_3120, 0x2a65_3120, 0x3120, None),
    (0xaaba_aaa4, 0x2_3130, 0x2a65_3130, 0x3130, None),
    (0xaaba_aaa5, 0x2_3320, 0x2a65_3320, 0x3320, Some(0)),
    (0xaaba_aaa6, 0x2_3330, 0x2a65_3330, 0x3330, Some(0)),
    (0xaaba_aaa7, 0x2_4100, 0x2a65_4100, 0x4100, Some(1)),
    (0xaaba_aaa8, 0x2_4200, 0x2a65_4200, 0x4200, Some(1)),
    (0xaaba_aaa9, 0x2_4300, 0x2a65_4300, 0x4300, Some(1)),
    (0xaaba_aaaa, 0x2_4400, 0x2a65_4400, 0x4400, Some(1)),
];
/// The daily demands whose active demand value is recorded into the history ids, paired in order.
pub const DAILY_DEMANDS: [u32; 12] = [
    0x2_1010, 0x2_1020, 0x2_1030, 0x2_3110, 0x2_3120, 0x2_3130, 0x2_3320, 0x2_3330, 0x2_4100, 0x2_4200, 0x2_4300,
    0x2_4400,
];
/// (demand, history) pairs for the residential supplies recorded in the idle census state.
pub const IDLE_SUPPLY_HISTORY: [(u32, u32); 4] =
    [(0x1001, 0x2a4e_2003), (0x1011, 0x4a5e_9485), (0x1021, 0xea5e_948a), (0x1031, 0x2a5e_948e)];
/// `DoIdle` state 2: (census key for `GetJobsBySensus`, history) of the commercial jobs, then their sum.
pub const IDLE_COMMERCIAL_JOBS: [(u32, u32); 5] =
    [(0x3111, 0x8a5e_950e), (0x3121, 0x0a5e_9515), (0x3131, 0x8a5e_954a), (0x3321, 0x8a5e_9552), (0x3331, 0xea5e_9557)];
pub const IDLE_COMMERCIAL_TOTAL: u32 = 0x0a4e_2056;
/// `DoIdle` state 2: the industrial jobs, then their sum.
pub const IDLE_INDUSTRIAL_JOBS: [(u32, u32); 4] =
    [(0x4101, 0x2a5e_95a1), (0x4201, 0x6a5e_95a7), (0x4301, 0x0a5e_95ac), (0x4401, 0xaa5e_95b1)];
pub const IDLE_INDUSTRIAL_TOTAL: u32 = 0x4a4e_206b;
/// `DoIdle` state 2: `QueryDemandValue` of demand 0x2000, and what is left of it after the jobs.
pub const IDLE_TOTAL_DEMAND: (u32, u32) = (0x2000, 0x6a93_1184);
pub const IDLE_REST_HISTORY: u32 = 0x8a93_1172;
/// Demand types whose supplies form the salary history, weighted by the twelve weights stored in the simulator, giving a weighted mean.
pub const SALARY_DEMAND_TYPES: [u32; 12] =
    [0x2111, 0x2112, 0x2113, 0x2114, 0x2121, 0x2122, 0x2123, 0x2124, 0x2131, 0x2132, 0x2133, 0x2134];
pub const IDLE_SALARY_HISTORY: u32 = 0x8a63_f30c;
/// Bit set of building purposes (2, 3 and 5 to 8) counted by developer type in the census.
pub const CENSUS_PURPOSE_MASK: u32 = 0x1ec;

/// Shared timer history for `DoIdle`, initialised on first use with interval 1024 and trend 0.
pub static TIMER_HISTORY_DO_IDLE: crate::land_value_simulator::TimerHistory =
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

/// Teardown at the end of `DoIdle`: records the timer's count against its history.
fn dynamic_limit_timer_drop(t: &mut crate::land_value_simulator::DynamicLimitTimer) {
    crate::land_value_simulator::dynamic_limit_timer_drop(t);
}

use framework::x86::cvttss2si as cvtt;

use avenue_mod_api::provider::schema::{DemandBlockFacts, DemandModifiersRecord};

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// Returns the curve's output at `x`, computed from its stored points.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// What `DoIdle`'s census loop does next with the cell scan (`cell_scan`).
enum ScanStep {
    Census(i32, i32),
    Merge,
}

impl DemandSimulator {
    /// Looks up the demand for an id. A missing id panics rather than calling through a null pointer.
    fn demand_at(&self, id: u32) -> Rc<dyn DemandInterface> {
        self.demands
            .borrow()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| panic!("demand {id:#x} missing: the original calls a null cISC4Demand*"))
    }

    /// Uses the nation, the neutral tax rate floored at 0.1 (NaN stays), and today's day number minus a stored start offset.
    /// For each of [`TAX_BLOCKS`], gets the min, max and average of the history from the start day to today into three shared out values.
    /// Sets the demand's tax modifier to the tax curve of `b * 0.1 / floor`, plus (cumulative ordinance factor - 1).
    /// Sets the demand's economy modifier to the nation's economy modifier for its type, plus a stored value for commercial (CO) or industrial (I) demands.
    /// The out values start at 0 here; they are uninitialised in the original.
    ///
    /// A mod may own this update (`economy.demand@1`): its answer, already checked by the slot's rules, becomes every
    /// block's modifiers (milli fixed point divided by 1000); a delegation runs the update above once; an owner that
    /// faulted skips the update and the modifiers last committed stay. Without an owner the facts are never built and
    /// the update is the original one.
    pub fn update_tax_and_economy_modifiers(&self) {
        match av_mods::site_slots::economy_demand(|| self.modifier_facts()) {
            av_mods::site_slots::SlotAnswer::Unclaimed | av_mods::site_slots::SlotAnswer::Delegate => {}
            av_mods::site_slots::SlotAnswer::Paused => return,
            av_mods::site_slots::SlotAnswer::Values(reply) => {
                // One value per block, in block order (the slot's rules).
                for ((_, id, ..), answer) in TAX_BLOCKS.into_iter().zip(&reply.values) {
                    let d = self.demand_at(id);
                    d.set_tax_modifier(answer.tax_modifier_milli.to_f32_lossy() / 1000.0f32);
                    d.set_economy_modifier(answer.economy_modifier_milli.to_f32_lossy() / 1000.0f32);
                }
                return;
            }
        }
        let app = ctx().sc4();
        let nation = app.get_nation();
        let hw = ctx().history_warehouse();
        let neutral = DemandSimulatorInterface::get_neutral_tax_rate(self);
        let sim = ctx().simulator();
        let today = sim.get_sim_date().expect("GetSimDate (the original does not check)");
        let start = SharedDate::new(today.day_number().wrapping_sub(self.history_days()));
        let floor = if 0.1f32 > neutral { 0.1f32 } else { neutral };
        let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 0.0f32);
        for (history, id, ord_id, demand_type, base) in TAX_BLOCKS {
            hw.get_min_max_average(history, &start, &*today, &mut a, &mut b, &mut c);
            let x = b * 0.1f32 / floor;
            let out = {
                let st = self.st.borrow();
                st.curve_140.as_deref().map_or(0.0, |c| curve_output(c, x))
            };
            let d = self.demand_at(id);
            let ord = self.ordinance_sim.borrow().clone().expect("+0x88 spOrdinanceSim (the original does not check)");
            let factor = ord.get_cumulative_factor(ord_id, 0);
            d.set_tax_modifier(out + (factor + -1.0f32));
            let add = base.map(|i| self.economy_modifiers()[i]);
            let e = nation
                .as_ref()
                .expect("GetNation (the original does not check)")
                .get_economy_modifier(DemandSimulator_DemandType(demand_type));
            d.set_economy_modifier(match add {
                None => e,
                Some(v) => v + e,
            });
        }
    }

    /// The facts of `economy.demand@1` for one modifier update: what [`Self::update_tax_and_economy_modifiers`] reads,
    /// read the same way, per block of [`TAX_BLOCKS`] in order, with each block's supply and demand. Every value is
    /// carried times 1000 (the supply and demand as they are), rounded half to even; NaN is carried as 0.
    fn modifier_facts(&self) -> DemandModifiersRecord {
        let milli = |v: f32| (f64::from(v) * 1000.0).round_ties_even().trunc_sat::<i32>();
        let whole = |v: f32| f64::from(v).round_ties_even().trunc_sat::<i32>();
        let nation = ctx().sc4().get_nation();
        let hw = ctx().history_warehouse();
        let neutral = DemandSimulatorInterface::get_neutral_tax_rate(self);
        let today = ctx().simulator().get_sim_date().expect("GetSimDate (the original does not check)");
        let start = SharedDate::new(today.day_number().wrapping_sub(self.history_days()));
        let floor = if 0.1f32 > neutral { 0.1f32 } else { neutral };
        let ord = self.ordinance_sim.borrow().clone().expect("+0x88 spOrdinanceSim (the original does not check)");
        let nation = nation.as_ref().expect("GetNation (the original does not check)");
        let blocks = TAX_BLOCKS
            .into_iter()
            .map(|(history, id, ord_id, demand_type, base)| {
                let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 0.0f32);
                hw.get_min_max_average(history, &start, &*today, &mut a, &mut b, &mut c);
                let d = self.demand_at(id);
                DemandBlockFacts {
                    demand: id,
                    demand_type,
                    tax_min_milli: milli(a),
                    tax_max_milli: milli(b),
                    tax_avg_milli: milli(c),
                    ordinance_factor_milli: milli(ord.get_cumulative_factor(ord_id, 0)),
                    nation_economy_milli: milli(nation.get_economy_modifier(DemandSimulator_DemandType(demand_type))),
                    stored_economy_milli: base.map_or(0, |i| milli(self.economy_modifiers()[i])),
                    supply: whole(d.query_supply_value()),
                    demand_value: whole(d.query_demand_value()),
                }
            })
            .collect();
        DemandModifiersRecord {
            system: av_mods::site_slots::economy_demand_system().0,
            date_day: today.day_number(),
            neutral_floor_milli: milli(floor),
            blocks,
        }
    }

    /// Looks at the lot at (x, z). If the lot exists and its building type is non-zero, finds the purpose from the building profile. Otherwise returns.
    /// Purposes 1, 2, 3 and 5 to 8 take the developer type for their purpose and the lot's wealth. The developer's desirability at (x, z) is read as a value divided by 100 and clamped to [0, 1].
    /// The units are the type's capacity (as u16) times that desirability.
    /// Commercial and industrial add units to their census slot (type + 1).
    /// Residential adds the cell workforce percent times units to the slot for its wealth and equilibrium bucket. The bucket is the truncated value of EQ / 50.1 + 1, clamped to [1, 4]. Units are then added to the slot for its wealth at 0x1001.
    /// Other purposes do nothing.
    pub fn perform_census(&self, x: i32, z: i32) {
        let lm = self.lot_manager.borrow().clone().expect("+0x78 spLotManager (the original does not check)");
        let Some(lot) = lm.get_lot(x, z, true) else { return };
        if !lot.has_capacity() {
            return;
        }
        let building_type = lot.get_building_type(true);
        if building_type == 0 {
            return;
        }
        let bds = self
            .building_development_sim
            .borrow()
            .clone()
            .expect("+0x70 spBuildingDevelopmentSim (the original does not check)");
        let purpose = bds.get_building_profile(building_type.cast_unsigned()).purpose;
        if purpose > 8 {
            return;
        }
        let commercial = (CENSUS_PURPOSE_MASK >> purpose) & 1 != 0;
        if !commercial && purpose != 1 {
            return;
        }
        let wealth = lot.get_occupant_wealth().0;
        let dev_type =
            bds.get_developer_type(BuildingOccupant_PurposeType(purpose), BuildingOccupant_WealthType(wealth));
        let dev = bds.get_developer_by_type(dev_type).expect("GetDeveloper (the original does not check)");
        let map = dev.get_desirability_map().expect("GetDesirabilityMap (the original does not check)");
        let des = f32::from(map.get_cell_value(x, z)) / 100.0f32;
        let lo = if 0.0f32 > des { 0.0f32 } else { des };
        let pct = if 1.0f32 < lo { 1.0f32 } else { lo };
        let cap = lot.get_capacity_by_developer_type(dev_type, false).trunc::<u16>();
        let units = f32::from(cap) * pct;
        if commercial {
            *self.st.borrow_mut().map_30.entry(dev_type.0.wrapping_add(1)).or_insert(0.0) += units;
            return;
        }
        let res = self.residential_sim.borrow().clone().expect("+0x90 spResidentialSim (the original does not check)");
        let workers = res.get_cell_workforce_percent(x.cast_unsigned(), z.cast_unsigned()) * units;
        let eq = res.get_cell_eq(x.cast_unsigned(), z.cast_unsigned());
        let level = cvtt(f32::from(cvtt(eq).trunc::<u8>()) / 50.1f32 + 1.0f32);
        let level = if level > 0 { level } else { 1 };
        let level = if level < 5 { level } else { 4 };
        let base = wealth << 4;
        let mut st = self.st.borrow_mut();
        let e = st.map_30.entry(base.wrapping_add(0x2100) | level.cast_unsigned()).or_insert(0.0);
        *e += workers;
        let e = st.map_30.entry(base.wrapping_add(0x1001)).or_insert(0.0);
        *e += units;
    }

    /// Runs the idle step in stages, chosen by the stage counter.
    /// Stage 2 records the census into the histories, truncated to integers: the four residential supplies; the commercial and industrial jobs and their sums; the value of demand 0x2000 and what remains after jobs are subtracted (negative or NaN becomes 0); and the salary mean. The salary mean is the supplies of the salary demand types weighted by the stored weights, using u64 sums and a 32-bit weight product. A zero count records 0. Then the stage becomes 3.
    /// Stage 0 updates the tax and economy modifiers, zeroes the census accumulator, and restarts the cell scan at (0, 0). The scan finishes at once if its rectangle has x1 > 0, y1 > 0, x2 < 0 or y2 < 0. The stage becomes 1 and the work continues as stage 1.
    /// Stage 1 runs the census slice under the dynamic limit timer for `ms`.
    pub fn do_idle(&self, ms: u32) {
        crate::land_value_simulator::idle_rz_timer_start();
        match self.idle_state() {
            2 => self.record_census_history(),
            0 => {
                self.update_tax_and_economy_modifiers();
                Self::zero_census_info(&mut self.st.borrow_mut().map_30);
                {
                    let mut st = self.st.borrow_mut();
                    let s = st.cell_scan.as_mut().expect("+0x28 the cell scan (Init builds it)");
                    s.x = 0;
                    s.z = 0;
                    s.state_flags &= !0xff;
                    if s.min_x > 0 || s.min_z > 0 || s.max_x < 0 || s.max_z < 0 {
                        s.state_flags = (s.state_flags & !0xff) | 2;
                    }
                }
                self.set_idle_state(1);
                self.census_slice(ms);
            }
            1 => self.census_slice(ms),
            _ => {}
        }
    }

    /// Records the census values into the history tables (stage 2 of the idle step).
    fn record_census_history(&self) {
        let hw = ctx().history_warehouse();
        for (id, history) in IDLE_SUPPLY_HISTORY {
            hw.record_history_data(history, cvtt(self.demand_at(id).query_supply_value()));
        }
        let mut commercial = 0i32;
        for (key, history) in IDLE_COMMERCIAL_JOBS {
            let j = DemandSimulatorInterface::get_jobs_by_sensus(self, key).trunc::<i32>();
            hw.record_history_data(history, j);
            commercial = commercial.wrapping_add(j);
        }
        hw.record_history_data(IDLE_COMMERCIAL_TOTAL, commercial);
        let mut industrial = 0i32;
        for (key, history) in IDLE_INDUSTRIAL_JOBS {
            let j = DemandSimulatorInterface::get_jobs_by_sensus(self, key).trunc::<i32>();
            hw.record_history_data(history, j);
            industrial = industrial.wrapping_add(j);
        }
        hw.record_history_data(IDLE_INDUSTRIAL_TOTAL, industrial);
        let total = self.demand_at(IDLE_TOTAL_DEMAND.0).query_demand_value();
        hw.record_history_data(IDLE_TOTAL_DEMAND.1, cvtt(total));
        let rest = total - commercial.cast_unsigned().to_f32_lossy() - industrial.cast_unsigned().to_f32_lossy();
        let rest = if 0.0f32 <= rest { rest } else { 0.0f32 };
        hw.record_history_data(IDLE_REST_HISTORY, cvtt(rest));
        let weights = self.st.borrow().salary_weights;
        let (mut count, mut weighted) = (0u64, 0u64);
        for (i, id) in SALARY_DEMAND_TYPES.into_iter().enumerate() {
            let v = cvtt(self.demand_at(id).query_supply_value());
            count = count.wrapping_add(i64::from(v).cast_unsigned());
            weighted = weighted.wrapping_add(u64::from(v.wrapping_mul(weights[i].cast_signed()).cast_unsigned()));
        }
        hw.record_history_data(
            IDLE_SALARY_HISTORY,
            weighted.checked_div(count).map_or(0, |mean| mean.trunc::<u32>().cast_signed()),
        );
        self.set_idle_state(3);
    }

    /// Scans cells under a time limit. The dynamic limit timer's deadline is now plus `ms` times the coefficient, and its step comes from the shared timer history.
    /// The clock is read only when the count's low 10 bits are zero. The slice stops once the deadline has passed (signed difference).
    /// The scan resumes from its saved position and steps x by 12 up to the rectangle's x limit. Then it resets x to its start and steps z by 12 up to its z limit, calling `PerformCensus` on each cell.
    /// When the scan is past the end, the census is merged and the stage becomes 2. Then the timer is destroyed.
    fn census_slice(&self, ms: u32) {
        let history = &TIMER_HISTORY_DO_IDLE;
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
        loop {
            timer.count = timer.count.wrapping_add(timer.interval);
            if timer.count.trailing_zeros() >= 10
                && (timer.deadline.wrapping_sub(mach_absolute_time()).cast_signed()) < 0
            {
                timer.timed_out = true;
                break;
            }
            if timer.timed_out {
                break;
            }
            let step = {
                let mut st = self.st.borrow_mut();
                let s = st.cell_scan.as_mut().expect("+0x28 the cell scan (Init builds it)");
                match s.state_flags.trunc::<u8>() {
                    0 => {
                        s.state_flags = (s.state_flags & !0xff) | 1;
                        ScanStep::Census(s.x, s.z)
                    }
                    2 => ScanStep::Merge,
                    _ => {
                        s.x = s.x.wrapping_add(s.step);
                        if s.x <= s.max_x {
                            ScanStep::Census(s.x, s.z)
                        } else {
                            s.x = s.min_x;
                            s.z = s.z.wrapping_add(s.step);
                            if s.z <= s.max_z {
                                ScanStep::Census(s.x, s.z)
                            } else {
                                s.state_flags = (s.state_flags & !0xff) | 2;
                                ScanStep::Merge
                            }
                        }
                    }
                }
            };
            match step {
                ScanStep::Census(x, z) => self.perform_census(x, z),
                ScanStep::Merge => {
                    self.merge_census();
                    self.set_idle_state(2);
                    break;
                }
            }
        }
        dynamic_limit_timer_drop(&mut timer);
    }

    /// Merges the census accumulator into the stored census by walking both maps side by side. The stored census is iterated while this loop inserts into it.
    /// Where the accumulator value minus the stored value is not zero (NaN counts), the difference is added to the demand with the same id, if it exists: region use 1 adds to supply, and region use 2 adds to demand.
    /// Then the stored census is set to the accumulator value.
    /// If the stored census is the shorter map, the walk goes past its end; here that panics.
    fn merge_census(&self) {
        let entries: Vec<(u32, f32)> = self.st.borrow().map_30.iter().map(|(k, v)| (*k, *v)).collect();
        let mut cursor = self.st.borrow().census.keys().next().copied();
        for (key, value) in entries {
            let cur =
                cursor.expect("DoIdle: the census (+0x48) is shorter than +0x30 (the original reads past its end)");
            let old = self.st.borrow().census[&cur];
            let delta = value - old;
            if delta != 0.0 {
                let d = self.demands.borrow().get(&key).cloned();
                if let Some(d) = d {
                    match d.get_region_use().0 {
                        2 => {
                            d.add_to_demand_value(delta);
                        }
                        1 => {
                            d.add_to_supply_value(delta);
                        }
                        _ => {}
                    }
                    self.st.borrow_mut().census.insert(key, value);
                }
            }
            cursor = self
                .st
                .borrow()
                .census
                .range((std::ops::Bound::Excluded(cur), std::ops::Bound::Unbounded))
                .next()
                .map(|(k, _)| *k);
        }
    }

    /// Runs `DoDemandIndexLinks`, then records the truncated active demand value of each of the [`DAILY_DEMANDS`] into [`HISTORY_IDS`], in order.
    pub fn do_daily_simulation(&self) {
        self.do_demand_index_links();
        let hw = ctx().history_warehouse();
        for (id, history) in DAILY_DEMANDS.into_iter().zip(HISTORY_IDS) {
            let v = self.demand_at(id).query_active_demand_value();
            hw.record_history_data(history, cvtt(v));
        }
    }
}

// =============================================================================================
// Ficha R5-O1-06c: the monthly simulation (connection utilization, export), the agent effects,
// the capacity updates and the message handler.
// =============================================================================================

pub const CLSID_DEMAND_SIMULATOR: u32 = 0x2990_bff2;
/// Bit set of connection types whose arrived traffic counts: types 1, 2, 3, 8, 10 and 12.
pub const TRAFFIC_CONNECTION_MASK: u32 = 0x150e;
/// The constant 1 / ln 2, used in the connection utilisation evaluation.
pub const INV_LN2: f32 = f32::from_bits(0x3fb8_aa3b);
/// `EvaluateConnectionUtilization`: the demands fed with the delta of the fourth economy modifier
/// (twice) and the third one.
pub const CONNECTION_DEMANDS: [u32; 3] = [0x4800, 0x4900, 0x3800];
/// History ids for the exports of developer types 1, 2 and 3.
pub const EXPORT_HISTORIES: [u32; 3] = [0xaa77_2f1d, 0x6a77_4f64, 0xca77_4f69];
/// Type key of the exemplar that holds the jobs-per-demand property (instance `a1 + a2`).
pub const JOBS_KEY_TYPE: u32 = 0x6534_284a;
pub const JOBS_KEY_GROUP: u32 = 0xc7bb_4816;
/// Property id for the (demand, percent) pairs of jobs-per-demand.
pub const PROP_JOBS_PER_DEMAND: u32 = 0x47bb_3f30;
/// Building property that turns off the occupancy effects.
pub const PROP_NO_AGENT_EFFECT: u32 = 0x2781_2844;
/// Ratio used when extrapolating the residential and business census without a population figure.
pub const DEFAULT_EXTRAPOLATION_RATIO: f32 = f32::from_bits(0x3f4c_cccd);
/// Message type ids that `do_message` dispatches on, beginning with the daily message.
pub const MSG_DAILY: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_TUNABLES: u32 = <msg::ReloadTunables as MessageId>::ID;
pub const MSG_SIM_BEGIN: u32 = <msg::IntervalBase as MessageId>::ID;
pub const MSG_REGION_A: u32 = <msg::ConnectionCreated as MessageId>::ID;
pub const MSG_REGION_B: u32 = <msg::ConnectionDeleted as MessageId>::ID;
pub const MSG_IDLE: u32 = <msg::Idle as MessageId>::ID;
pub const MSG_MONTHLY: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_LINKS: u32 = <msg::TutorialRestart as MessageId>::ID;
pub const MSG_OCCUPANCY: u32 = <msg::LotStateChanged as MessageId>::ID;

/// The 100% percentage value passed when adding an occupant agent effect.
pub const PERCENTAGE_ONE_HUNDRED: f32 = 1.0;

/// Returns the boolean value of the property. With no holder or no property, returns false.
fn prop_bool(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut bool) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_bool(out) != 0,
        None => false,
    }
}

fn msg_lot(msg: &MessageRef) -> Option<Rc<dyn LotInterface>> {
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
}

/// A `std::set<RegionalCityInterface*>` of `EvaluateConnectionUtilization`: only membership and size
/// are read, so the pointers are kept as addresses (the cities stay alive in `keep`).
fn city_addr(c: Option<&Rc<dyn RegionalCityInterface>>) -> usize {
    c.map_or(0, |c| Rc::as_ptr(c).cast::<()>() as usize)
}

impl DemandSimulator {
    fn f128_at(&self, i: usize) -> f32 {
        self.economy_modifiers()[i]
    }

    fn set_f128_at(&self, i: usize, v: f32) {
        let mut f = self.economy_modifiers();
        f[i] = v;
        self.set_economy_modifiers(f);
    }

    /// Zeroes the commercial and industrial accumulators. For every connection of a traffic type in [`TRAFFIC_CONNECTION_MASK`], adds the traffic arrived for its property holder (as u32) to the industrial accumulator, then multiplies that accumulator by the industrial multiplier. Connected cities are looked up but the result is unused.
    /// Connections fall into six groups, each a list of connections of given types plus a set of cities on the far side: A = types 3 and 12; B = 8, excluding cities in A; C = 2, excluding cities in both A and B; D = 10, excluding cities in A, B and C at once (since B excludes A, C and D keep every city); E = 1; F = 7, 11 and 6. A group's count is its first list's size plus its set's size (F also adds the type-6 list), and is at least 1.
    /// The commercial accumulator gains the sum of log base 2 of each group's count, weighted by entries of the weight vector: A by entry 2, B by 6, C by 0, D by 11, E by 1, F by 7.
    /// Airport trips (from the city's airport developer, as u32) add trips times one airport factor to commercial and trips times another to industrial. Seaport trips add trips times a seaport factor to industrial and trips times another seaport factor to commercial.
    /// Seaport factors are swapped relative to the intended design, kept as in the original (see `seaport_trip_factors`).
    /// Finally, the change in the industrial accumulator since the start of this call is added to the supply of demands 0x4800 and 0x4900, and the change in the commercial accumulator is added to the supply of demand 0x3800.
    pub fn evaluate_connection_utilization(&self) {
        let old130 = self.f128_at(2);
        let old134 = self.f128_at(3);
        self.set_f128_at(2, 0.0);
        self.set_f128_at(3, 0.0);
        let ns = self.neighbors_sim.borrow().clone().expect("+0x80 spNeighborsSim (the original does not check)");
        let mut all = Vec::new();
        ns.get_all_connections(&mut all);
        for c in &all {
            let t = c.get_type().cast_unsigned();
            if t <= 12 && (TRAFFIC_CONNECTION_MASK >> t) & 1 != 0 {
                let traffic = ctx().traffic_sim();
                let holder = c.as_isc_property_holder();
                let n = traffic.get_traffic_arrived(holder.as_ref(), 3).cast_unsigned();
                self.set_f128_at(3, n.to_f32_lossy() + self.f128_at(3));
            }
        }
        self.set_f128_at(3, self.traffic_arrived_factor() * self.f128_at(3));
        let mut connected = Vec::new();
        ns.get_connected_cities(&mut connected, false);
        let mut keep: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        let mut list_of = |t: u32| -> (usize, Vec<usize>) {
            let mut l = Vec::new();
            ns.get_connections_of_type(NeighborsSimulator_ConnectionType(t), &mut l);
            let mut cities = Vec::with_capacity(l.len());
            for c in &l {
                let city = c.get_city_on_other_side_of_connection();
                cities.push(city_addr(city.as_ref()));
                keep.extend(city);
            }
            (l.len(), cities)
        };
        use std::collections::BTreeSet;
        let at_least_1 = |n: usize| -> i32 {
            let n = n.trunc::<i32>();
            if n > 0 { n } else { 1 }
        };
        let (n3, c3) = list_of(3);
        let mut set_a: BTreeSet<usize> = c3.into_iter().collect();
        let (_, c12) = list_of(12);
        set_a.extend(c12);
        let count_a = at_least_1(n3.wrapping_add(set_a.len()));
        let (n8, c8) = list_of(8);
        let set_b: BTreeSet<usize> = c8.into_iter().filter(|c| !set_a.contains(c)).collect();
        let count_b = at_least_1(n8.wrapping_add(set_b.len()));
        // C and D leave a city out only when it is in every earlier set at once (A and B; A, B and C).
        // B never holds a city of A, so in practice C keeps every type-2 city and D every type-10 city.
        let (n2, c2) = list_of(2);
        let set_c: BTreeSet<usize> = c2.into_iter().filter(|c| !(set_a.contains(c) && set_b.contains(c))).collect();
        let count_c = at_least_1(n2.wrapping_add(set_c.len()));
        let (n10, c10) = list_of(10);
        let set_d: BTreeSet<usize> =
            c10.into_iter().filter(|c| !(set_a.contains(c) && set_b.contains(c) && set_c.contains(c))).collect();
        let count_d = at_least_1(n10.wrapping_add(set_d.len()));
        let (n1, c1) = list_of(1);
        let set_e: BTreeSet<usize> = c1.into_iter().collect();
        let count_e = at_least_1(n1.wrapping_add(set_e.len()));
        let (n7, c7) = list_of(7);
        let mut set_f: BTreeSet<usize> = c7.into_iter().collect();
        let (_, c11) = list_of(11);
        set_f.extend(c11);
        let (n6, c6) = list_of(6);
        set_f.extend(c6);
        let count_f = at_least_1(n7.wrapping_add(set_f.len()).wrapping_add(n6));
        let v = self.st.borrow().connection_weights.clone();
        // Natural logarithm of a count, using the emulated x86 libm single-precision `logf`.
        let lg = |n: i32| framework::x86_libm::logf(n.to_f32_lossy());
        let mut acc = lg(count_a) * v[2];
        acc += lg(count_b) * v[6];
        acc += lg(count_c) * v[0];
        acc += lg(count_d) * v[11];
        acc += lg(count_e) * v[1];
        acc += lg(count_f) * v[7];
        self.set_f128_at(2, acc * INV_LN2 + self.f128_at(2));
        let city = self.city.borrow().clone().expect("+0x60 spCity (the original does not check)");
        let air = city.get_airport_developer().expect("GetAirportDeveloper (the original does not check)");
        let n = air.get_num_airport_trips().cast_unsigned().to_f32_lossy();
        self.set_f128_at(2, self.airport_trip_factor() * n + self.f128_at(2));
        self.set_f128_at(3, n * self.airport_trip_traffic_factor() + self.f128_at(3));
        let sea = city.get_seaport_developer().expect("GetSeaportDeveloper (the original does not check)");
        let n = sea.get_num_seaport_trips().cast_unsigned().to_f32_lossy();
        // The seaport factors are swapped relative to the intended design, as in the original (a rule may reorder them). The industrial accumulator uses seaport_trip_factor (default 2.0) and the commercial accumulator uses seaport_trip_utilization_factor (default 20.0), where the intended values are 20 for industrial and 2 for commercial.
        let (industrial_factor, commercial_factor) = self.seaport_trip_factors();
        let new134 = industrial_factor * n + self.f128_at(3);
        self.set_f128_at(3, new134);
        self.set_f128_at(2, n * commercial_factor + self.f128_at(2));
        let d134 = new134 - old134;
        self.demand_at(CONNECTION_DEMANDS[0]).add_to_supply_value(d134);
        self.demand_at(CONNECTION_DEMANDS[1]).add_to_supply_value(d134);
        let f130 = self.f128_at(2);
        self.demand_at(CONNECTION_DEMANDS[2]).add_to_supply_value(f130 - old130);
        drop(keep);
    }

    /// The (industrial, commercial) factors for a seaport trip in `evaluate_connection_utilization`. By default these are 2 for industrial and 20 for commercial, the swapped values the original uses.
    /// The rule `seaport_trip_factor_order` orders them when a mod set it ([`crate::extension::seaport_trip_factor_order`]).
    pub fn seaport_trip_factors(&self) -> (f32, f32) {
        let factors = (self.seaport_trip_factor(), self.seaport_trip_utilization_factor());
        let order = crate::extension::with_rules(crate::extension::seaport_trip_factor_order);
        crate::extension::ordered_pair(factors, order)
    }

    /// Applies only to demand ids 0x1010, 0x1020 and 0x1030. Computes x as the city's population ratio GetPopulation(id + 1) / GetPopulation(id) (0.8 when the latter is not positive), times its workforce percentage, times amount.
    /// The four populations id + 0x1101 to id + 0x1104 split x in proportion to their values. Their sum is used as the divisor; if the sum is zero it is set to 1 along with the first population. Each share, p * x / sum, is added to the supply of demands id + 0x11101 to id + 0x11104 and passed to growth extrapolation for id + 0x110k.
    pub fn extrapolate_residential_census(&self, c: &dyn RegionalCityInterface, id: u32, amount: f32) {
        let v = id.wrapping_sub(0x1010);
        if v > 32 || (0x1_0001_0001u64 >> v) & 1 == 0 {
            return;
        }
        let p = c.get_population_by_type(id);
        let q = c.get_population_by_type(id.wrapping_add(1));
        let ratio = if p > 0 { q.to_f32_lossy() / p.to_f32_lossy() } else { DEFAULT_EXTRAPOLATION_RATIO };
        let x = ratio * c.get_workforce_percentage().0 * amount;
        let keys = [0x1101u32, 0x1102, 0x1103, 0x1104].map(|k| id.wrapping_add(k));
        let pops = keys.map(|k| c.get_population_by_type(k));
        let sum = pops[1].wrapping_add(pops[0]).wrapping_add(pops[2]).wrapping_add(pops[3]);
        let z = i32::from(sum == 0);
        let fsum = sum.wrapping_add(z).to_f32_lossy();
        let shares = [pops[0].wrapping_add(z), pops[1], pops[2], pops[3]].map(|n| n.to_f32_lossy() * x / fsum);
        for (i, s) in shares.iter().enumerate() {
            self.demand_at(id.wrapping_add(0x11101 + i.trunc::<u32>())).add_to_supply_value(*s);
        }
        for (k, s) in keys.iter().zip(shares) {
            c.extrapolate_growth(*k, s);
        }
    }

    /// Applies only to demand ids 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300 and 0x4400.
    /// x is the population ratio GetPopulation(id + 1) / GetPopulation(id) (0.8 when not positive) times amount. x is added to the supply of demand id + `0x1_0001` and passed to growth extrapolation for id + 1.
    /// Then the jobs-per-unit values j1, j2, j3 for demand id + 1 (computed with a zero argument) are used: j1 * x, j2 * x and x * j3 are added to the demand of 0x12010, 0x12020 and 0x12030, and growth extrapolation runs for 0x2010, 0x2020 and 0x2030.
    pub fn extrapolate_business_census(&self, c: &dyn RegionalCityInterface, id: u32, amount: f32) {
        if !matches!(id, 0x3110 | 0x3120 | 0x3130 | 0x3320 | 0x3330 | 0x4100 | 0x4200 | 0x4300 | 0x4400) {
            return;
        }
        let p = c.get_population_by_type(id);
        let q = c.get_population_by_type(id.wrapping_add(1));
        let ratio = if p > 0 { q.to_f32_lossy() / p.to_f32_lossy() } else { DEFAULT_EXTRAPOLATION_RATIO };
        let x = ratio * amount;
        let key = id.wrapping_add(0x1_0001);
        self.demand_at(key).add_to_supply_value(x);
        c.extrapolate_growth(id.wrapping_add(1), x);
        // out[0] still holds the map key in the original (the same stack slot).
        let mut jobs = [f32::from_bits(key), 0.0, 0.0, 0.0];
        DemandSimulatorInterface::calculate_jobs_per_unit_of_demand(self, &mut jobs, id.wrapping_add(1), 0);
        let j = [jobs[1] * x, jobs[2] * x, x * jobs[3]];
        for (i, (d, g)) in [(0x12010u32, 0x2010u32), (0x12020, 0x2020), (0x12030, 0x2030)].into_iter().enumerate() {
            self.demand_at(d).add_to_demand_value(j[i]);
            c.extrapolate_growth(g, j[i]);
        }
    }

    /// Reads the regional city of the simulator (its position is used; size is not; null is not checked) and copies the cities into a vector.
    /// For each developer of the building development simulator, by type: with id = its subtype, if today is at least 66 days past the day of the last successful build for id, the source demand's query demand minus query supply is the amount that can be exported.
    /// If that exportable amount is at least 10, every city gets values[city] = tax rate(id) * 3.0 (the map persists across developers) and the vector is sorted ascending by these values.
    /// Per city: n is the allowable extrapolation for id, capped at 1000. The amount is n, or the remaining amount `left` (as an integer) if n exceeds it. When the amount is above 9, growth extrapolation runs for id, the amount is added to the supply of demand id + `0x1_0000` and to the sum for the developer's type (1, 2 or 3), residential and business census extrapolations run, and left decreases by the amount. The developer ends once left drops below 10.
    /// Finally, the three sums are recorded in the history ([`EXPORT_HISTORIES`]).
    pub fn export_demand(&self) {
        let app = ctx().sc4();
        let own = app.get_regional_city();
        {
            let own = own.as_ref().expect("GetRegionalCity (the original does not check)");
            let (mut a, mut b) = (0i32, 0i32);
            own.get_position(&mut a, &mut b);
            own.get_city_size(&mut a, &mut b);
        }
        let mut cities: Vec<Rc<dyn RegionalCityInterface>> = self.connected_cities.borrow().clone();
        let mut values = CompareCitiesForExport { city_values: BTreeMap::new() };
        let mut sums = [0i32; 3];
        let bds = self
            .building_development_sim
            .borrow()
            .clone()
            .expect("+0x70 spBuildingDevelopmentSim (the original does not check)");
        let developers = bds.get_developers();
        for dev in developers.values() {
            let id = dev.get_sub_type().cast_unsigned();
            let last =
                bds.get_day_of_last_successful_build(BuildingDevelopmentSimulator_DeveloperType(id)).cast_unsigned();
            let sim = ctx().simulator();
            let today = sim.get_sim_date().expect("GetSimDate (the original does not check)").day_number();
            if today <= last || today - last < 66 {
                continue;
            }
            let src = dev.get_source_demand().expect("GetSourceDemand (the original does not check)");
            let wanted = src.query_demand_value();
            let mut left = wanted - src.query_supply_value();
            if !(left >= 10.0f32) {
                continue;
            }
            let conn = self.connected_cities.borrow().clone();
            for c in &conn {
                let (mut a, mut b) = (0i32, 0i32);
                c.get_position(&mut a, &mut b);
                c.get_city_size(&mut a, &mut b);
                let v = c.get_tax_rate(id);
                values.city_values.insert(ByAddress(c.clone()), v * 3.0f32);
            }
            let cmp = values.clone();
            let value_of =
                |c: &Rc<dyn RegionalCityInterface>| cmp.city_values.get(&ByAddress(c.clone())).copied().unwrap_or(0.0);
            framework::libcxx::sort(&mut cities, |x, y| value_of(x) < value_of(y));
            drop(cmp);
            let key = id.wrapping_add(0x1_0000);
            for c in &cities {
                let n = c.get_allowable_extrapolation(id);
                let n = if n >= 1001 { 1000 } else { n };
                let amount = if n.to_f32_lossy() > left { cvtt(left) } else { n };
                if amount > 9 {
                    let famt = amount.to_f32_lossy();
                    c.extrapolate_growth(id, famt);
                    self.demand_at(key).add_to_supply_value(famt);
                    match dev.get_type() {
                        1 => sums[0] = sums[0].wrapping_add(amount),
                        2 => sums[1] = sums[1].wrapping_add(amount),
                        3 => sums[2] = sums[2].wrapping_add(amount),
                        _ => {}
                    }
                    self.extrapolate_residential_census(&**c, id, famt);
                    self.extrapolate_business_census(&**c, id, famt);
                    left -= famt;
                }
                if 10.0f32 > left {
                    break;
                }
            }
        }
        let hw = ctx().history_warehouse();
        for (h, v) in EXPORT_HISTORIES.into_iter().zip(sums) {
            hw.record_history_data(h, v);
        }
    }

    /// Runs `evaluate_connection_utilization` and `export_demand`, then sets a state field from 3 to 0.
    pub fn do_monthly_simulation(&self) {
        self.evaluate_connection_utilization();
        self.export_demand();
        if self.idle_state() == 3 {
            self.set_idle_state(0);
        }
        // The transient cap relief follows the mods' amounts.
        self.sync_transient_cap_relief();
    }

    /// Calls the simulation-begin step of every demand, by id.
    pub fn simulator_begin(&self) {
        let demands: Vec<Rc<dyn DemandInterface>> = self.demands.borrow().values().cloned().collect();
        for d in &demands {
            d.simulation_begin();
        }
    }

    /// Applies the agent effects registered for this building type (none: nothing), in order. Each effect's demand is looked up by id; a missing demand is a panic.
    /// A non-zero supply delta (NaN counts as non-zero) adds delta * pct to supply. A non-zero demand delta adds delta * pct to demand. Both are negated when `add` is false.
    /// An effect with both values zero is skipped, so no empty entry is kept.
    pub fn add_agent_effect(&self, building_type: u32, add: bool, pct: Percentage) {
        let Some(list) = with_agent_effect_map(|m| m.get(&building_type).cloned()) else { return };
        for e in &list {
            let d = self.demands.borrow().get(&e.demand).cloned();
            let demand = || {
                d.clone()
                    .unwrap_or_else(|| panic!("demand {:#x} missing: the original calls a null cISC4Demand*", e.demand))
            };
            if e.supply_effect != 0.0f32 {
                let v = e.supply_effect * pct.0;
                demand().add_to_supply_value(if add { v } else { -v });
            }
            if e.demand_effect != 0.0f32 {
                let v = e.demand_effect * pct.0;
                demand().add_to_demand_value(if add { v } else { -v });
            }
        }
    }

    /// Looks up the building profile. With a non-zero purpose (0: nothing), finds the developer type for (purpose, wealth), sums the u16 capacities under that type in the profile's maps, and adds that sum to the supply of the demand with that id (nothing if absent). The sum is negated when `add` is false.
    pub fn update_capacity(&self, building_type: u32, wealth: BuildingOccupant_WealthType, add: bool) {
        let bds = self
            .building_development_sim
            .borrow()
            .clone()
            .expect("+0x70 spBuildingDevelopmentSim (the original does not check)");
        let profile = bds.get_building_profile(building_type);
        if profile.purpose == 0 {
            return;
        }
        let dev_type = bds.get_developer_type(BuildingOccupant_PurposeType(profile.purpose), wealth).0;
        let mut sum = 0i32;
        for m in &profile.lookup_maps {
            if let Some(v) = m.get(&dev_type) {
                sum = sum.wrapping_add(i32::from(*v));
            }
        }
        let Some(d) = self.demands.borrow().get(&dev_type).cloned() else { return };
        d.add_to_supply_value((if add { sum } else { sum.wrapping_neg() }).to_f32_lossy());
    }

    /// A null demand returns true. If a demand is already registered under the new demand's id, it is shut down and released. The new demand is then registered under its id, and the function returns true.
    pub fn add_demand_to_simulator(&self, demand: Option<Rc<dyn DemandInterface>>) -> bool {
        let Some(d) = demand else { return true };
        let id = d.get_id().cast_unsigned();
        let old = self.demands.borrow().get(&id).cloned();
        if let Some(old) = old {
            old.shutdown();
        }
        self.demands.borrow_mut().insert(id, d);
        true
    }

    /// Handles the occupancy-change message: reads the lot, the old and new states, the building type (if 0, falls back to the lot's building type; still 0: nothing) and the wealth.
    /// Does nothing if both states agree on whether `(state & 0xfe) == 2`, or if the lot's building has [`PROP_NO_AGENT_EFFECT`] set to true.
    /// Otherwise applies the agent effect for the type with add = the new state is 2 or 3, at 100%, and updates capacity with the wealth and the same add flag.
    pub fn occupancy_changed(&self, msg: &MessageRef) {
        let lot = msg_lot(msg);
        let old_state = msg.get_data(1).trunc::<u32>();
        let new_state = msg.get_data(2).trunc::<u32>();
        let mut building_type = msg.get_data(3).trunc::<u32>();
        let wealth = msg.get_data(4).trunc::<u32>();
        let now = new_state & 0xfe == 2;
        if (old_state & 0xfe == 2) == now {
            return;
        }
        if building_type == 0 {
            let l = lot.as_ref().expect("the message's lot (the original does not check)");
            building_type = l.get_building_type(true).cast_unsigned();
            if building_type == 0 {
                return;
            }
        }
        let l = lot.as_ref().expect("the message's lot (the original does not check)");
        if let Some(b) = l.get_building() {
            let holder = b.as_occupant().as_property_holder();
            let mut off = false;
            prop_bool(holder.as_ref(), PROP_NO_AGENT_EFFECT, &mut off);
            if off {
                return;
            }
        }
        self.add_agent_effect(building_type, now, Percentage(PERCENTAGE_ONE_HUNDRED));
        self.update_capacity(building_type, BuildingOccupant_WealthType(wealth), now);
    }
}

#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_save_round_trip;

#[cfg(test)]
mod tests_behaviour;

#[cfg(test)]
mod tests_links_tax;

#[cfg(test)]
mod tests_census_walk;
#[cfg(test)]
mod tests_connections;
#[cfg(test)]
mod tests_demand_slot;
#[cfg(test)]
mod tests_export_demand;
