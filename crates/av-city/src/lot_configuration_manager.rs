//! Statics for this unit. The header constants of the initializer (`kPercentage*`, `k_zero`/`k_one`) are kept once, where their types live.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::LotConfigurationInterface;
use framework::libcxx::{UnorderedMap, UnorderedSet};

thread_local! {
    /// Maps configuration IDs to configurations. The hash map uses a max load factor of 1.0.
    pub static LOT_CONFIGURATION_MAP: RefCell<UnorderedMap<u32, Rc<dyn LotConfigurationInterface>>> =
        RefCell::new(UnorderedMap::new());
}

/// Sets up the header constants, then the two empty hash containers above, whose destructors are registered to run at exit.
pub fn global_init() {
    LOT_CONFIGURATION_MAP.with(|_| ());
    THREAD_STATE.with(|_| ());
}

// The lot configuration manager.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Weak;

use av_iface::*;
use framework::libcxx::ByAddress;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// The message the manager listens to: the post-city-init message (`MSG_CITY_POST_INIT`). Until it arrives, no configuration has its styles, capacities or building flag set by `init_building_information`, and the tract developer finds no lot for a style.
pub const MSG_LOT_CONFIGURATIONS_CHANGED: u32 = <msg::CityPostInit as MessageId>::ID;
/// Group of the lot configuration exemplars `AddLotConfigurationStatic` accepts (-1459891342).
pub const LOT_CONFIGURATION_GROUP: u32 = 0xa8fb_d372;
/// Type id `LoadAllStandardLotConfigurations` asks the spRM key list for (1697917002).
pub const LOT_CONFIGURATION_KEY_LIST_TYPE: u32 = 0x6534_284a;
/// Class ID of the lot configuration manager.
pub const CLSID_LOT_CONFIGURATION_MANAGER: u32 = 0x2990_62c0;

thread_local! {
    /// Whether the statics have been initialized.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// The detail byte that `StaticInit` and `ReadLotConfiguration` read from the preferences.
/// Null preferences crash the original.
fn preferences_detail() -> u8 {
    let p = ctx().preferences();
    let b = p.bytes();
    b[0xf16]
}

/// Enumerates the standard lot configuration keys: the resource manager's available list for type 0x6534284a, in list order. A count of 0 stops. Returns false when the resource manager is null or the list is not returned.
pub fn enum_lot_configuration_keys(f: &mut dyn FnMut(&PersistResourceKey)) -> bool {
    let Some(rm) = ctx().try_rm() else { return false };
    let Some(list) = rm.get_available_resource_list_for_type(LOT_CONFIGURATION_KEY_LIST_TYPE) else { return false };
    if list.size() == 0 {
        return false;
    }
    for i in 0..list.size() {
        f(&list.get_key(i));
    }
    true
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

type LotSet = UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>;

/// One entry of `filter_cache`, a map from filter to its list of configurations,
/// keyed by the filter's address (the map's ordering on pointers).
pub struct FilterCacheEntry {
    pub filter: Rc<dyn LotConfigurationFilterInterface>,
    /// The cached search (null until the first `GetLotConfigurationsByFilter` after a flush).
    pub configs: Option<Vec<Rc<dyn LotConfigurationInterface>>>,
}

/// LotConfigurationManager (sizeof 0x50).
pub struct LotConfigurationManager {
    /// Self handle: `init`/`shutdown` are interface methods the game calls through `&dyn` that hand the
    /// object to the message server (`as_target`), so no `Rc` reaches them (docs/ARCHITECTURE.md).
    me: Weak<Self>,
    /// Whether the manager has been initialized.
    initialized: Cell<bool>,
    /// Reference count: a counted class (its last release runs Shutdown, `COUNTED_CLASSES`).
    ref_count: framework::refcount::RefCount,
    /// The building development simulator. Init takes a reference to it.
    building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// The flora simulator.
    flora_sim: RefCell<Option<Rc<dyn FloraSimulatorInterface>>>,
    /// The prop manager.
    prop_manager: RefCell<Option<Rc<dyn PropManagerInterface>>>,
    /// The registered filters and their cached searches.
    pub filter_cache: RefCell<BTreeMap<usize, FilterCacheEntry>>,
}

framework::concrete_slot!(LotConfigurationManager);

fn addr<T: ?Sized>(r: &Rc<T>) -> usize {
    Rc::as_ptr(r).cast::<()>() as usize
}

impl LotConfigurationManager {
    /// Creates the manager with all fields zeroed.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                initialized: Cell::new(false),
                ref_count: framework::refcount::RefCount::new(0),
                building_development_sim: RefCell::new(None),
                flora_sim: RefCell::new(None),
                prop_manager: RefCell::new(None),
                filter_cache: RefCell::new(BTreeMap::new()),
            });
            LotConfigurationManager::publish_concrete(&rc);
            rc
        }
    }

    fn as_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4LotConfigurationManager used after its last Rc")
    }

    /// Runs once: unregisters itself from the game service, releases every configuration in the map in its order, and clears the map.
    pub fn static_shutdown(_p: *mut c_void) -> bool {
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(false));
        ctx().sc4().unregister_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        let all: Vec<Rc<dyn LotConfigurationInterface>> =
            LOT_CONFIGURATION_MAP.with(|m| m.borrow().values().cloned().collect());
        if all.is_empty() {
            return true;
        }
        LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().clear());
        true
    }

    /// Adds a configuration from a key, but only for keys of group 0xa8fbd372, through the by-key add method of the interface.
    pub fn add_lot_configuration_static(key: &PersistResourceKey, mgr: &dyn LotConfigurationManagerInterface) {
        if key.group_id != LOT_CONFIGURATION_GROUP {
            return;
        }
        mgr.add_lot_configuration_by_key(key);
    }

    /// Loads the standard configurations: each key of type 0x6534284a from the resource manager's list is added via `add_lot_configuration_static`, then the list is released.
    pub fn load_all_standard_lot_configurations(&self) {
        let me = self.as_target_mgr();
        enum_lot_configuration_keys(&mut |k| Self::add_lot_configuration_static(k, &*me));
    }

    fn as_target_mgr(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4LotConfigurationManager used after its last Rc")
    }

    /// Does nothing when already initialized with the same preferences detail. A different detail shuts the statics down first. Registers `static_shutdown` with the game service, loads the standard configurations and records the detail.
    pub fn static_init(mgr: &Self) -> bool {
        let detail = preferences_detail();
        let inited = STATIC_INITIALIZED.with(std::cell::Cell::get);
        let cur = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.static_init_detail));
        if inited && cur == detail {
            return true;
        }
        if inited && cur != detail {
            Self::static_shutdown(std::ptr::null_mut());
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        ctx().sc4().register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        mgr.load_all_standard_lot_configurations();
        THREAD_STATE.with(|tls| tls.static_init_detail.set(detail));
        true
    }

    /// For every family ID of the primary building object, walks the family's building types in set order. For each type: takes its key, merges its occupant groups into an ordered set, looks up its exemplar from the resource manager and reads its bool property 0x2781283f (no exemplar or a false value sets the flag), and folds its capacity into a min (starting at 0xffff) and a max (starting at 0).
    /// Then sets the configuration's min and max capacity (both 0 when min > max), empties its building-type vector and refills it with the set in order, and stores the flag.
    /// The property-holder accessor is called once, since it is a pure getter.
    pub fn init_building_information(&self, cfg: &Rc<dyn LotConfigurationInterface>) {
        let mut groups: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
        let mut occ_groups: Vec<u32> = Vec::new();
        let mut min_cap: u16 = 0xffff;
        let mut max_cap: u16 = 0;
        let mut flag = false;
        if let Some(prim) = cfg.get_primary_building_configuration_object() {
            let obj = prim;
            for &family in &obj.ids {
                let sim = self.building_development_sim.borrow().clone().expect("+0x20 null (the original crashes)");
                let mut types: UnorderedSet<u32> = UnorderedSet::new();
                sim.get_building_types_by_family(&mut types, family);
                for &t in types.iter() {
                    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                    sim.get_building_key_from_type(t, &mut key);
                    ::av_lib::occupant::Occupant::get_occupant_groups_of_key(&key, &mut occ_groups);
                    for &g in &occ_groups {
                        groups.insert(g);
                    }
                    let mut prop = false;
                    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
                    let ex =
                        rm.get_resource(&key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>());
                    if let Some(ex) = &ex {
                        let h = ex.as_isc_property_holder();
                        prop_bool(h.as_ref(), 0x2781_283f, &mut prop);
                    }
                    if !prop {
                        flag = true;
                    }
                    let cap = (sim.get_building_profile(t).word_8 & 0xffff) as u16;
                    if cap < min_cap {
                        min_cap = cap;
                    }
                    if cap > max_cap {
                        max_cap = cap;
                    }
                }
            }
        }
        if min_cap > max_cap {
            min_cap = 0;
            max_cap = 0;
        }
        let conc = ::av_networks::lot_configuration::LotConfiguration::concrete(cfg)
            .expect("InitBuildingInformation writes a cSC4LotConfiguration (av-networks)");
        conc.min_building_capacity.set(min_cap);
        conc.max_building_capacity.set(max_cap);
        {
            let mut v = conc.styles.borrow_mut();
            v.clear();
            v.extend(groups.iter().copied());
        }
        conc.byte_d0.set(u8::from(flag));
    }

    /// Frees every cached vector of the filter map. The filters stay registered.
    pub fn flush_cached_lot_configuration_searches(&self) {
        for e in self.filter_cache.borrow_mut().values_mut() {
            e.configs = None;
        }
    }

    /// Reads a configuration from a key: creates a new configuration, takes a reference, and loads it with the preferences detail. On failure it is released, and the out parameter still points at it. On success it is initialized.
    pub fn read_lot_configuration(
        &self,
        key: &PersistResourceKey,
        out: &mut Option<Rc<::av_networks::lot_configuration::LotConfiguration>>,
    ) -> bool {
        *out = None;
        let c = ::av_networks::lot_configuration::LotConfiguration::new();
        *out = Some(c.clone());
        let ok = c.load(key, preferences_detail());
        if !ok {
            return ok;
        }
        c.init();
        ok
    }

    /// Returns false for a null configuration. Otherwise saves the configuration to the segment.
    pub fn write_lot_configuration(
        &self,
        key: &PersistResourceKey,
        cfg: Option<&Rc<::av_networks::lot_configuration::LotConfiguration>>,
        seg: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        match cfg {
            None => false,
            Some(c) => c.save(key, seg),
        }
    }

    /// Inserts `c` into the caller's set, `AddRef` first (every Get*`ByX` does it, duplicate or not).
    fn add_to_set(set: &mut LotSet, c: &Rc<dyn LotConfigurationInterface>) {
        set.insert(ByAddress(c.clone()));
    }

    fn map_snapshot() -> Vec<Rc<dyn LotConfigurationInterface>> {
        LOT_CONFIGURATION_MAP.with(|m| m.borrow().values().cloned().collect())
    }
}

/// This IID exists only in Avenue and is not in the original binary (see its interface lookup).
pub const IID_PORT_LOT_CONFIGURATION_MANAGER: u32 = 0xffff_0d84;
impl framework::object::InterfaceId for LotConfigurationManager {
    const IID: u32 = IID_PORT_LOT_CONFIGURATION_MANAGER;
}
framework::role_slot!(LotConfigurationManager);

impl Object for LotConfigurationManager {
    // Answers the manager's own interface ID and 0xc8edbec0 with the object itself, and the serializable interface ID 0xe4fda3d4 with its serializable face. Adds a reference on success. The concrete face serves the lot configuration editor, since read and write are not virtual.
    // Adding a reference increments the count. Releasing decrements it while the count is 2 or more. Otherwise it shuts down, and the Rc frees the memory.
    framework::interfaces! { LotConfigurationManager [ref_count => LotConfigurationManagerInterface::shutdown] {
        dyn Object,
        dyn LotConfigurationManagerInterface,
        dyn Serializable,
        struct LotConfigurationManager,
    } }
}

/// Shuts down, then destroys the filter map. The cached vectors drop with it.
impl Drop for LotConfigurationManager {
    fn drop(&mut self) {
        // Shutdown without SL::spMS2 removal: a TargetRef needs the Rc, which is gone here.
        if self.initialized.get() {
            drop(self.building_development_sim.borrow_mut().take());
            drop(self.flora_sim.borrow_mut().take());
            drop(self.prop_manager.borrow_mut().take());
            self.initialized.set(false);
        }
    }
}

impl Serializable for LotConfigurationManager {
    /// Writes state: version 1 as a uint16, then the three services through the serializable writer. Returns whether the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let su = s;
        {
            let b = self.building_development_sim.borrow();
            ::av_lib::load_save::write_serializable_rc(su, b.as_ref());
        }
        {
            let f = self.flora_sim.borrow();
            ::av_lib::load_save::write_serializable_rc(su, f.as_ref());
        }
        {
            let p = self.prop_manager.borrow();
            ::av_lib::load_save::write_serializable_rc(su, p.as_ref());
        }
        !s.get_error()
    }

    /// Reads state: the version must be 1, otherwise returns false and reads nothing. Reads the three services through the serializable reader without adding a reference, using IIDs 0x7813eae, 0x6c66177 and 0x28326f3e. Each slot is cleared first, and the previous Rc is dropped. Returns whether the stream has no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 1 {
            return false;
        }
        let su = s;
        let b: Option<Rc<dyn BuildingDevelopmentSimulatorInterface>> =
            ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.building_development_sim.borrow_mut() = b;
        let f: Option<Rc<dyn FloraSimulatorInterface>> =
            ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.flora_sim.borrow_mut() = f;
        let p: Option<Rc<dyn PropManagerInterface>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.prop_manager.borrow_mut() = p;
        !s.get_error()
    }

    framework::gzclsid! {
        /// Returns the class identifier of the lot configuration manager.
        return CLSID_LOT_CONFIGURATION_MANAGER
    }
}

/// Looks up the property and reads its boolean value.
/// Returns false and leaves `out` untouched when the property is missing.
/// The same helper exists in `civic_building_simulator.rs`.
fn prop_bool(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut bool) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_bool(out) != 0,
        None => false,
    }
}

impl MessageTarget2Interface for LotConfigurationManager {
    /// On the post-city-init message, re-initializes building information for every configuration in map order.
    /// Always returns `true`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::CityPostInit(_) => {
                for c in Self::map_snapshot() {
                    self.init_building_information(&c);
                }
                true
            }
            _ => true,
        })
    }
}

impl LotConfigurationManagerInterface for LotConfigurationManager {
    /// Runs once: performs static initialization, takes a reference on the three services if not already held, and subscribes to the post-city-init notification when the message service (spMS2) is available.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        Self::static_init(self);
        if self.building_development_sim.borrow().is_none() {
            let s = ctx().building_development_sim();
            *self.building_development_sim.borrow_mut() = Some(s);
        }
        if self.flora_sim.borrow().is_none() {
            let s = ctx().flora_sim();
            *self.flora_sim.borrow_mut() = Some(s);
        }
        if self.prop_manager.borrow().is_none() {
            let s = ctx().prop_manager();
            *self.prop_manager.borrow_mut() = Some(s);
        }
        if let Some(ms2) = ms2() {
            ms2.subscribe::<msg::CityPostInit>(&self.as_target());
        }
        true
    }

    /// Returns `true` if not initialized.
    /// Otherwise removes the notification when the message service exists, then releases and clears the three service references.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        if let Some(ms2) = ms2() {
            ms2.unsubscribe::<msg::CityPostInit>(&self.as_target());
        }
        drop(self.building_development_sim.borrow_mut().take());
        drop(self.flora_sim.borrow_mut().take());
        drop(self.prop_manager.borrow_mut().take());
        self.initialized.set(false);
        true
    }

    /// Matches the existing entry by id.
    /// Found and removing: flushes cached searches and erases it without releasing.
    /// Found and replacing: releases the old entry, takes a reference to the new one, no flush.
    /// Not found: removing does nothing; adding takes a reference, records every family id, flushes cached searches and inserts.
    /// Always `true`.
    fn add_lot_configuration(
        &self,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        add_mode: bool,
    ) -> bool {
        let cfg = lot_configuration.expect("AddLotConfiguration(null) (the original crashes)");
        let id = cfg.get_id().cast_unsigned();
        let old = LOT_CONFIGURATION_MAP.with(|m| m.borrow().get(&id).cloned());
        // (the original Releases the replaced configuration: the map's `Rc` drop)
        if old.is_some() {
            if !add_mode {
                self.flush_cached_lot_configuration_searches();
                LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().remove(&id));
                return true;
            }
            LOT_CONFIGURATION_MAP.with(|m| {
                if let Some(v) = m.borrow_mut().get_mut(&id) {
                    *v = cfg.clone();
                }
            });
            return true;
        }
        if !add_mode {
            return true;
        }
        let families = cfg.get_family_id_array();
        THREAD_STATE.with(|tls| {
            let s = &tls.lot_configuration_family_id_set;
            let mut s = s.borrow_mut();
            for &f in families.iter() {
                s.insert(f);
            }
        });
        self.flush_cached_lot_configuration_searches();
        LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().insert(id, cfg.clone()));
        true
    }

    /// Reads the configuration for the key and adds it in add mode, then releases the read reference.
    fn add_lot_configuration_by_key(&self, key: &PersistResourceKey) -> bool {
        let mut c = None;
        if !self.read_lot_configuration(key, &mut c) {
            return false;
        }
        let c = c.expect("ReadLotConfiguration true without a configuration");
        let dync: Rc<dyn LotConfigurationInterface> = c.clone();
        self.add_lot_configuration(Some(&dync), true)
    }

    /// Returns `false` if no configuration has the id.
    /// Otherwise removes it through the add path in removal mode and returns its result.
    fn remove_lot_configuration(&self, id: u32) -> bool {
        let c = LOT_CONFIGURATION_MAP.with(|m| m.borrow().get(&id).cloned());
        match c {
            Some(c) => self.add_lot_configuration(Some(&c), false),
            None => false,
        }
    }

    fn get_lot_configuration(&self, id: u32) -> Option<Rc<dyn LotConfigurationInterface>> {
        LOT_CONFIGURATION_MAP.with(|m| m.borrow().get(&id).cloned())
    }

    /// A registered filter uses a cached list, built on demand in map order from the entries it accepts and sorted by address; each entry takes a reference before insertion, and the list's size is returned.
    /// Otherwise walks the map in order, keeping entries when the filter is null or accepts them, taking a reference and inserting; returns the count.
    fn get_lot_configurations_by_filter(
        &self,
        out_configs: &mut LotSet,
        lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) -> u32 {
        if let Some(f) = lot_configuration_filter {
            let key = addr(f);
            let mut cache = self.filter_cache.borrow_mut();
            if let Some(e) = cache.get_mut(&key) {
                if e.configs.is_none() {
                    let mut v: Vec<Rc<dyn LotConfigurationInterface>> = Vec::new();
                    for c in Self::map_snapshot() {
                        if f.is_lot_configuration_included(Some(&c)) {
                            v.push(c);
                        }
                    }
                    // std::__sort<__less<unsigned long>> (addresses are unique: any sort agrees).
                    framework::libcxx::sort(&mut v, |a, b| addr(a) < addr(b));
                    e.configs = Some(v);
                }
                let v = e.configs.as_ref().expect("cached search");
                for c in v {
                    out_configs.insert(ByAddress(c.clone()));
                }
                return v.len().trunc::<u32>();
            }
        }
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            let take = match lot_configuration_filter {
                None => true,
                Some(f) => f.is_lot_configuration_included(Some(&c)),
            };
            if take {
                Self::add_to_set(out_configs, &c);
                n = n.wrapping_add(1);
            }
        }
        n
    }

    /// Adds a reference to and inserts every configuration that belongs to the family, returning the count.
    fn get_lot_configurations_by_family(&self, out_configs: &mut LotSet, family_id: u32) -> u32 {
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            if c.belongs_to_family(family_id) {
                Self::add_to_set(out_configs, &c);
                n = n.wrapping_add(1);
            }
        }
        n
    }

    /// Adds a reference to and inserts every configuration whose size matches the given pair, returning the count.
    fn get_lot_configurations_by_size(&self, out_configs: &mut LotSet, width: u32, depth: u32) -> u32 {
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            let (mut x, mut z) = (0u32, 0u32);
            c.get_size(&mut x, &mut z);
            if x == width && z == depth {
                Self::add_to_set(out_configs, &c);
                n = n.wrapping_add(1);
            }
        }
        n
    }

    /// Releases each element in the set, in its order, then empties the set.
    fn clear_lot_configuration_set(&self, out_configs: &mut LotSet) {
        out_configs.clear();
    }

    /// Walks the map in order without using the filter cache, keeping entries when the filter is null or accepts them, and inserts their ids; returns the count.
    fn get_lot_configuration_ids_by_filter(
        &self,
        out_ids: &mut UnorderedSet<u32>,
        lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) -> u32 {
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            let take = match lot_configuration_filter {
                None => true,
                Some(f) => f.is_lot_configuration_included(Some(&c)),
            };
            if take {
                out_ids.insert(c.get_id().cast_unsigned());
                n = n.wrapping_add(1);
            }
        }
        n
    }

    fn get_lot_configuration_ids_by_family(&self, out_ids: &mut UnorderedSet<u32>, family_id: u32) -> u32 {
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            if c.belongs_to_family(family_id) {
                out_ids.insert(c.get_id().cast_unsigned());
                n = n.wrapping_add(1);
            }
        }
        n
    }

    fn get_lot_configuration_ids_by_size(&self, out_ids: &mut UnorderedSet<u32>, width: u32, depth: u32) -> u32 {
        let mut n = 0u32;
        for c in Self::map_snapshot() {
            let (mut x, mut z) = (0u32, 0u32);
            c.get_size(&mut x, &mut z);
            if x == width && z == depth {
                out_ids.insert(c.get_id().cast_unsigned());
                n = n.wrapping_add(1);
            }
        }
        n
    }

    /// Clears the output.
    /// Returns `false` for a null configuration or family 0.
    /// Otherwise the first building object whose id list contains the family is returned through the output, and `true` is returned.
    fn lot_configuration_has_building_family(
        &self,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        family_id: u32,
        mut out_object: Option<&mut Option<Rc<LotConfigObject>>>,
    ) -> bool {
        if let Some(o) = out_object.as_deref_mut() {
            *o = None;
        }
        let Some(cfg) = lot_configuration else { return false };
        if family_id == 0 {
            return false;
        }
        let objs = cfg.get_lot_configuration_object_array();
        for o in objs.iter() {
            let obj = o;
            if obj.kind == 0 && obj.ids.contains(&family_id) {
                if let Some(out) = out_object {
                    *out = Some(o.clone());
                }
                return true;
            }
        }
        false
    }

    /// Clears the output.
    /// Returns `false` for a null configuration or type 0.
    /// Otherwise scans the building objects for one whose id list contains the type, or whose ids include a family the building simulator reports the type belongs to; that object is returned through the output and `true` is returned.
    /// Returns `false` if none matches.
    fn lot_configuration_has_building_type(
        &self,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        building_type: u32,
        mut out_object: Option<&mut Option<Rc<LotConfigObject>>>,
    ) -> bool {
        if let Some(o) = out_object.as_deref_mut() {
            *o = None;
        }
        let Some(cfg) = lot_configuration else { return false };
        if building_type == 0 {
            return false;
        }
        let objs = cfg.get_lot_configuration_object_array();
        for o in objs.iter() {
            let obj = o;
            if obj.kind != 0 {
                continue;
            }
            let mut hit = obj.ids.contains(&building_type);
            if !hit {
                // `(end - begin) >> 2` taken as an int (testl/jle).
                let n = obj.ids.len().trunc::<i32>();
                if n > 0 {
                    let sim =
                        self.building_development_sim.borrow().clone().expect("+0x20 null (the original crashes)");
                    for &f in obj.ids.iter().take(n.wrap::<usize>()) {
                        if sim.is_building_in_family(building_type, f) {
                            hit = true;
                            break;
                        }
                    }
                }
            }
            if hit {
                if let Some(out) = out_object {
                    *out = Some(o.clone());
                }
                return true;
            }
        }
        false
    }

    /// Registers a filter keyed by its address, with no cached search, unless it is already registered.
    /// A null filter is not stored: filtered queries never look up key 0, and null already means unfiltered there.
    fn register_lot_configuration_filter(
        &self,
        lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) {
        let Some(f) = lot_configuration_filter else { return };
        self.filter_cache
            .borrow_mut()
            .entry(addr(f))
            .or_insert_with(|| FilterCacheEntry { filter: f.clone(), configs: None });
    }
    /// Finds the filter's entry by address; if present, drops its cached list and removes the entry.
    fn unregister_lot_configuration_filter(&self, filter: Option<&Rc<dyn LotConfigurationFilterInterface>>) {
        let Some(f) = filter else { return };
        self.filter_cache.borrow_mut().remove(&addr(f));
    }

    /// Returns the lot configuration map.
    /// Because the trait returns a shared pointer, this hands out a snapshot of the static map.
    fn get_lot_configuration_map(&self) -> Rc<UnorderedMap<u32, Rc<dyn LotConfigurationInterface>>> {
        LOT_CONFIGURATION_MAP.with(|m| {
            let mut out = UnorderedMap::new();
            for (k, v) in m.borrow().iter() {
                out.insert(*k, v.clone());
            }
            Rc::new(out)
        })
    }

    /// Returns the family id set as a snapshot, as with the lot configuration map.
    fn get_lot_configuration_family_id_set(&self) -> Rc<UnorderedSet<u32>> {
        THREAD_STATE.with(|tls| {
            let s = &tls.lot_configuration_family_id_set;
            let mut out = UnorderedSet::new();
            for k in s.borrow().iter() {
                out.insert(*k);
            }
            Rc::new(out)
        })
    }

    /// Clears the output.
    /// A family the building simulator rejects gives `false`.
    /// Otherwise sizes the lot from the family's maximum footprint in cells (width × 0.0625, truncated, plus one), and builds a new configuration with a fresh GUID id, that size, no families, slopes 90/0/5, growth stage 1, no water, empty zone, wealth and purpose sets, no walls or fences, and one building object (kind 0) centred on the lot, covering the footprint with the family as its only id.
    /// The new configuration is returned through the output with a reference taken.
    fn create_generic_lot_configuration(
        &self,
        out_configuration: &mut Option<Rc<dyn LotConfigurationInterface>>,
        building_family: u32,
    ) -> bool {
        *out_configuration = None;
        let sim = self.building_development_sim.borrow().clone().expect("+0x20 null (the original crashes)");
        if !sim.is_building_family_type_valid(building_family) {
            return false;
        }
        // -0x48: {0, 0, 1.0, 1.0} (movabs 0x3f8000003f800000 at -0x40).
        let mut r = Rect2D { right: 0.0, bottom: 0.0, left: 1.0, top: 1.0 };
        let fams = vec![building_family];
        self.get_max_footprint_for_building_families(&fams, &mut r);
        // Scale factor 0.0625 (1/16) that converts the width to cells.
        let w = r.right * f32::from_bits(0x3d80_0000);
        let h = f32::from_bits(0x3d80_0000) * r.bottom;
        let c = ::av_networks::lot_configuration::LotConfiguration::new();
        let guid = create_guid();
        let sx = cvttss2si(w).wrapping_add(1);
        let sz = cvttss2si(h).wrapping_add(1);
        c.id.set(guid);
        c.size_x.set(sx.trunc::<u8>());
        c.size_z.set(sz.trunc::<u8>());
        *c.family_ids.borrow_mut() = Rc::new(Vec::new());
        c.maximum_slope_before_foundation.set(f32::from_bits(0x40a0_0000));
        // Slope limits: maximum 90.0, minimum 0.
        c.maximum_slope.set(f32::from_bits(0x42b4_0000));
        c.minimum_slope.set(0.0);
        c.growth_stage.set(1);
        c.is_compatible_with_water.set(0);
        // Each of the three flag lists (zone, wealth and purpose types) is cleared to zero length.
        c.zone_types.borrow_mut().clear();
        c.wealth_types.borrow_mut().clear();
        c.purpose_types.borrow_mut().clear();
        *c.retaining_wall_ids.borrow_mut() = Rc::new(Vec::new());
        *c.fence_ids.borrow_mut() = Rc::new(Vec::new());
        *c.fence_positions.borrow_mut() = Rc::new(Vec::new());
        let half = f32::from_bits(0x3f00_0000);
        let x = (sx.wrapping_shl(4).to_f32_lossy()) * half;
        let z = (sz.wrapping_shl(4).to_f32_lossy()) * half;
        let hw = r.right * half;
        let hh = half * r.bottom;
        let obj = LotObject {
            kind: 0,
            flags_1: 0,
            byte_2: 0,
            flags_3: 0,
            x,
            y: 0.0,
            z,
            rect_10: hw + x,
            rect_14: hh + z,
            rect_18: x - hw,
            rect_1c: z - hh,
            dword_20: 0,
            // Unlike the original game, `f24` is never written: the original copies stack garbage
            // into the object's id.
            // Zero here.
            object_id: 0,
            ids: fams,
        };
        *c.objects.borrow_mut() = Rc::new(vec![Rc::new(obj)]);
        *out_configuration = Some(c as Rc<dyn LotConfigurationInterface>);
        true
    }

    /// Repairs a configuration and returns the first fix applied, or 0 if none:
    /// 1 removes an id the building simulator rejects; 2 removes an object left without ids; 3 resizes a rect to its family footprint; 4 reports a rect outside the lot without fixing it; 5 recenters a position within its rect; 6 removes the first retaining wall lacking a key and stops.
    /// Only building, prop and flora objects are examined.
    /// Edits work on copies that are written back, with a new reference per object, only when something changed.
    fn fix_lot_configuration(&self, lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>) -> i32 {
        let cfg = lot_configuration.expect("null cISC4LotConfiguration (the original crashes)");
        let (mut sx, mut sz) = (0u32, 0u32);
        cfg.get_size(&mut sx, &mut sz);
        let conc = ::av_networks::lot_configuration::LotConfiguration::concrete(cfg)
            .expect("FixLotConfiguration edits a cSC4LotConfiguration (av-networks)");
        let mut objs: Vec<LotObject> = conc.objects.borrow().iter().map(|o| (**o).clone()).collect();
        let mut changed = false;
        let mut code = 0i32;
        let first = |code: &mut i32, v: i32| {
            if *code == 0 {
                *code = v;
            }
        };
        if !objs.is_empty() {
            // Constants -0.05 and 0.001.
            let m005 = f32::from_bits(0xbd4c_cccd);
            let c001 = f32::from_bits(0x3a83_126f);
            let lim_x = ((sx << 4).to_f32_lossy() + m005) + c001;
            let lim_z = ((sz << 4).to_f32_lossy() + m005) + c001;
            // Constants 0.049 (minimum edge) and 0.5.
            let min_edge = f32::from_bits(0x3d48_b43a);
            let half = f32::from_bits(0x3f00_0000);
            let bsim = self.building_development_sim.borrow().clone();
            let flora = self.flora_sim.borrow().clone();
            let props = self.prop_manager.borrow().clone();
            let mut i: i32 = 0;
            loop {
                let idx = i.wrap::<usize>();
                let kind = objs[idx].kind;
                if kind <= 4 && (0x13u32 >> kind) & 1 != 0 {
                    if !objs[idx].ids.is_empty() {
                        let mut j: i32 = 0;
                        loop {
                            let id = objs[idx].ids[j.wrap::<usize>()];
                            let ok = match kind {
                                0 => bsim.as_ref().expect("+0x20 null").is_building_family_type_valid(id),
                                1 => props.as_ref().expect("+0x30 null").is_prop_family_type_valid(id),
                                4 => flora.as_ref().expect("+0x28 null").is_flora_family_type_valid(id),
                                _ => true,
                            };
                            if !ok {
                                objs[idx].ids.remove(j.wrap::<usize>());
                                changed = true;
                                j -= 1;
                                first(&mut code, 1);
                            }
                            j += 1;
                            if objs[idx].ids.len() <= j.wrap::<usize>() {
                                break;
                            }
                        }
                    }
                    if objs[idx].ids.is_empty() {
                        objs.remove(idx);
                        changed = true;
                        i -= 1;
                        first(&mut code, 2);
                    } else {
                        let o = &objs[idx];
                        let w = o.rect_10 - o.rect_18;
                        let d = o.rect_14 - o.rect_1c;
                        // Initial rect: right 1, bottom 1, left 0, top 0.
                        let mut r = Rect2D { right: 1.0, bottom: 1.0, left: 0.0, top: 0.0 };
                        match kind {
                            0 => self.get_max_footprint_for_building_families(&o.ids, &mut r),
                            4 => self.get_max_footprint_for_flora_families(&o.ids, &mut r),
                            1 => self.get_max_footprint_for_prop_families(&o.ids, &mut r),
                            _ => {}
                        }
                        let (fw, fh) = if (o.byte_2 | 2) == 3 { (r.bottom, r.right) } else { (r.right, r.bottom) };
                        let o = &mut objs[idx];
                        // ucomiss + jne: unordered (NaN) counts as equal.
                        let differs = |v: f32| v != 0.0;
                        let min_x;
                        if differs(w - fw) || differs(d - fh) {
                            let hw = fw * half;
                            let hh = fh * half;
                            min_x = o.x - hw;
                            o.rect_18 = min_x;
                            o.rect_1c = o.z - hh;
                            o.rect_10 = hw + o.x;
                            o.rect_14 = hh + o.z;
                            changed = true;
                            first(&mut code, 3);
                        } else {
                            min_x = o.rect_18;
                        }
                        if code == 0
                            && (min_edge > min_x || min_edge > o.rect_1c || o.rect_10 > lim_x || o.rect_14 > lim_z)
                        {
                            code = 4;
                        }
                        if min_x > o.x || o.x > o.rect_10 || o.rect_1c > o.z || o.z > o.rect_14 {
                            o.x = (min_x + o.rect_10) * half;
                            o.z = (o.rect_1c + o.rect_14) * half;
                            changed = true;
                            first(&mut code, 5);
                        }
                    }
                }
                i += 1;
                if objs.len() <= i.wrap::<usize>() {
                    break;
                }
            }
        }
        if changed {
            *conc.objects.borrow_mut() = Rc::new(objs.into_iter().map(Rc::new).collect());
        }
        // The retaining wall id array, which the original edits in place.
        let mut walls: Vec<u32> = conc.retaining_wall_ids.borrow().to_vec();
        if !walls.is_empty() {
            let bsim = self.building_development_sim.borrow().clone().expect("+0x20 null");
            // -0x60: zeroed once, reused by every call.
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let mut j = 0usize;
            while j < walls.len() {
                if !bsim.get_lot_retaining_wall_key_from_type(walls[j], &mut key) {
                    walls.remove(j);
                    *conc.retaining_wall_ids.borrow_mut() = Rc::new(walls);
                    first(&mut code, 6);
                    return code;
                }
                j += 1;
            }
        }
        code
    }

    /// Computes the largest footprint needed by the given building families, starting from a 4×4 rect.
    /// For each id that is a valid building type with a profile, the rect is widened by its occupant size in x and z; otherwise each building type of the family with a profile is considered.
    /// Occupant sizes come from the extended building profile, read by building type.
    fn get_max_footprint_for_building_families(&self, family_ids: &[u32], out_rect: &mut Rect2D) {
        let sim = self.building_development_sim.borrow().clone().expect("+0x20 null (the original crashes)");
        *out_rect = Rect2D { right: 4.0, bottom: 4.0, left: 0.0, top: 0.0 };
        let n = family_ids.len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        let widen = |r: &mut Rect2D, t: u32| {
            let e = ::av_sim::building_development_simulator::BuildingDevelopmentSimulator::building_profile_ext(t)
                .unwrap_or_default();
            let (x, z) = (f32::from_bits(e.occupant_size_bits[0]), f32::from_bits(e.occupant_size_bits[2]));
            if x > r.right {
                r.right = x;
            }
            if z > r.bottom {
                r.bottom = z;
            }
        };
        for &t in &family_ids[..n.wrap::<usize>()] {
            if sim.is_building_type_valid(t) && sim.get_building_profile_ptr(t).is_some() {
                widen(out_rect, t);
            } else {
                let mut types = Vec::new();
                if sim.get_building_types_by_family_vec(&mut types, t) != 0 {
                    for &bt in &types {
                        if sim.get_building_profile_ptr(bt).is_some() {
                            widen(out_rect, bt);
                        }
                    }
                }
            }
        }
    }

    /// Computes the largest footprint for the given flora families, starting from a 2×2 rect, via the flora simulator.
    /// Per id, the flora's static data is used; otherwise each type of the family with data is considered.
    /// Extents are widened to twice the data's extent field.
    fn get_max_footprint_for_flora_families(&self, family_ids: &[u32], out_rect: &mut Rect2D) {
        let sim = ctx().flora_sim();
        *out_rect = Rect2D { right: 2.0, bottom: 2.0, left: 0.0, top: 0.0 };
        let n = family_ids.len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        let widen = |r: &mut Rect2D, d: &Rc<StaticFloraData>| {
            let v = d.float_3c + d.float_3c;
            if v > r.right {
                r.right = v;
            }
            let v = d.float_3c + d.float_3c;
            if v > r.bottom {
                r.bottom = v;
            }
        };
        for &t in &family_ids[..n.wrap::<usize>()] {
            if let Some(d) = sim.get_static_flora_data(t) {
                widen(out_rect, &d);
            } else {
                let mut types = UnorderedSet::new();
                if sim.get_flora_types_by_family(&mut types, t) != 0 {
                    for &ft in types.iter() {
                        if let Some(d) = sim.get_static_flora_data(ft) {
                            widen(out_rect, &d);
                        }
                    }
                }
            }
        }
    }

    /// Computes the largest footprint for the given prop families, starting from a 2×2 rect, via the prop manager.
    /// Per id, the prop profile is used; otherwise each type of the family with a profile is considered.
    /// Extents are widened by the profile's occupant size in x and z.
    fn get_max_footprint_for_prop_families(&self, family_ids: &[u32], out_rect: &mut Rect2D) {
        let pm = ctx().prop_manager();
        *out_rect = Rect2D { right: 2.0, bottom: 2.0, left: 0.0, top: 0.0 };
        let n = family_ids.len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        let widen = |r: &mut Rect2D, p: &PropOccupant_PropProfile| {
            let x = f32::from_bits(p.values[0]);
            if x > r.right {
                r.right = x;
            }
            let z = f32::from_bits(p.values[2]);
            if z > r.bottom {
                r.bottom = z;
            }
        };
        for &t in &family_ids[..n.wrap::<usize>()] {
            if let Some(p) = pm.get_prop_profile_ptr(t) {
                widen(out_rect, &p);
            } else {
                let mut types = Vec::new();
                if pm.get_prop_types_by_family(&mut types, t) != 0 {
                    for &pt in &types {
                        if let Some(p) = pm.get_prop_profile_ptr(pt) {
                            widen(out_rect, &p);
                        }
                    }
                }
            }
        }
    }

    /// Clears the output.
    /// For each id (count read first), a building, flora or prop object resolves to a valid type through its simulator, appended; otherwise the family's types are added (building types directly, flora types in set order, prop types at the end).
    /// Other kinds add nothing.
    fn get_object_id_array(&self, lot_object: Option<&LotConfigObject>, out_ids: &mut Vec<u32>) {
        out_ids.clear();
        let Some(o) = lot_object else { return };
        if o.ids.is_empty() {
            return;
        }
        let n = o.ids.len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        for &id in &o.ids[..n.wrap::<usize>()] {
            match o.kind {
                0 => {
                    let s = ctx().building_development_sim();
                    if s.is_building_type_valid(id) {
                        out_ids.push(id);
                    } else {
                        s.get_building_types_by_family_vec(out_ids, id);
                    }
                }
                4 => {
                    let s = ctx().flora_sim();
                    if s.is_flora_type_valid(id) {
                        out_ids.push(id);
                    } else {
                        let mut set = UnorderedSet::new();
                        s.get_flora_types_by_family(&mut set, id);
                        out_ids.extend(set.iter().copied());
                    }
                }
                1 => {
                    let s = ctx().prop_manager();
                    if s.is_prop_type_valid(id) {
                        out_ids.push(id);
                    } else {
                        let mut v = Vec::new();
                        s.get_prop_types_by_family(&mut v, id);
                        out_ids.extend_from_slice(&v);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The concrete LotConfigObject (64 bytes, av_networks).
type LotObject = ::av_networks::lot_configuration::LotConfigurationObject;

/// Creates the GUID used as a generic configuration's id, via the framework's COM service.
fn create_guid() -> u32 {
    ctx().fw().com_ref().create_guid()
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si;

/// U10 (nothing grows): the manager refreshes every configuration's styles, capacities and related state on the post-city-init message (0x26d31ec1).
/// Listening for a different message left every configuration without styles, so the tract developer found no configuration for an anchor style (0x3000) or a building style, and no lot ever developed.
#[cfg(test)]
mod tests_u10_message {
    use super::*;
    use ::av_networks::lot_configuration::LotConfiguration;
    use av_iface::msg::{self, MessageId};
    use framework::message2::StandardMessage;

    #[test]
    fn post_city_init_refreshes_building_information() {
        assert_eq!(MSG_LOT_CONFIGURATIONS_CHANGED, 0x26d3_1ec1, "Init / DoMessage");
        assert_eq!(MSG_LOT_CONFIGURATIONS_CHANGED, <av_iface::msg::CityPostInit as av_iface::msg::MessageId>::ID);
        // No primary building object: initializing building information empties the styles and zeroes the related fields, the no-type path that the has-type test checks.
        let c = LotConfiguration::new();
        *c.styles.borrow_mut() = vec![3, 4];
        c.min_building_capacity.set(7);
        c.byte_d0.set(1);
        let d: Rc<dyn LotConfigurationInterface> = c.clone();
        LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().insert(0x1234, d));
        let m = LotConfigurationManager::new();
        let msg: MessageRef = StandardMessage::new();
        msg.set_type(0x26d3_15c1);
        assert!(m.do_message(&msg));
        assert_eq!(*c.styles.borrow(), vec![3, 4], "another message changes nothing");
        msg.set_type(<msg::CityPostInit as MessageId>::ID);
        assert!(m.do_message(&msg));
        assert!(c.styles.borrow().is_empty());
        assert_eq!((c.min_building_capacity.get(), c.max_building_capacity.get(), c.byte_d0.get()), (0, 0, 0));
        LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().clear());
    }
}

#[cfg(test)]
mod tests_registry;
