//! The port developer is the abstract base of the airport and seaport developers.
//! The pure hooks (`GetSimulatorType`, `GetTripsForPort`, `OnStageChange`, `OnNewLotCreated`, `SendAdvisorUpgradeMessage`, `DoMonthlyTick`, `UpdateBudget`, `GetAllocatedFunding`) and the virtual calls the base makes on itself go through [`PortDeveloperHost`], which the derived class implements. Methods that need them take the host as a parameter, with no stored back-pointer.
//! The lot list is a `Vec<PortLotRef>` (push and remove only, iterated from the front). The type configs and the unsigned rule list are also `Vec`s.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};

/// Class ID of the port developer.
pub const CLSID_PORT_DEVELOPER: u32 = 0x0a2c4eee;
/// Interface ID of the message target 2 interface, held as a subobject.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Interface ID of the serializable interface, held as a subobject.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;

/// Exemplar resource type and group of the tunables (`0x67cd5fa16534284a`, readTunableVars /
/// loadLotConfiguration).
pub const PORT_EXEMPLAR_TYPE: u32 = 0x6534284a;
pub const PORT_EXEMPLAR_GROUP: u32 = 0x67cd5fa1;
/// Property holding the instance IDs of the port type exemplars, read when the tunables are loaded.
pub const PROP_PORT_TYPE_IDS: u32 = 0x8a270fc3;

/// Message types the developer registers for at init and handles in `do_message`.
pub const MSG_LOT_STATE_CHANGED: u32 = <msg::LotStateChanged as MessageId>::ID;
pub const MSG_LOAD_FINISHED: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_SIM_NEW_MONTH: u32 = <msg::GraphsView as MessageId>::ID;
/// The message types the developer subscribes to at init, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::LotStateChanged, msg::CityPostInit, msg::OccupantInserted];
/// Occupant property that makes `do_message` skip the occupant.
pub const PROP_SKIP_OCCUPANT: u32 = 0x029244db;
/// Occupant type for building occupants.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
/// Message type for recording history data.
pub const MSG_RECORD_HISTORY: u32 = <msg::RecordHistoryData as MessageId>::ID;

/// A `PortLot` of the list. The developer owns it: it is created when port lots are read or
/// inserted, and freed when a lot is removed or on shutdown.
/// The derived class writes fields (such as trips), hence the `RefCell`.
pub type PortLotRef = Rc<RefCell<PortLot>>;

// ---------------------------------------------------------------- cPortTypeConfig

/// `cPortGrowthRule` (0x20 B, `_Znwm(32)` in `cPortTypeConfig::LoadConfiguration`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PortGrowthRule {
    /// The stage index.
    pub index: u32,
    /// The lot configuration of the stage (inserting a lot compares rule 0; swapping a lot builds
    /// it).
    pub lot_configuration_id: u32,
    /// Monthly cost (the required budget is computed from it, and the monthly simulation sums it).
    pub cost: i64,
    /// Trip capacity (used when reporting port usage and when checking whether growth is
    /// triggered).
    pub trips: u32,
    /// What growing to the next stage withdraws from the budget.
    pub upgrade_cost: i64,
}

/// Port type configuration, built by loading a type exemplar's properties.
#[derive(Clone, Debug, PartialEq)]
pub struct PortTypeConfig {
    pub f8: u32,
    /// Index of the type in the tunables (-1 until the configuration is loaded; writing saves it).
    pub index: i32,
    /// The number of rules.
    pub rule_count: u32,
    /// Efficiency below which the lot decays (checked in the monthly simulation).
    pub efficiency_threshold: f32,
    /// A list of growth rules.
    pub rules: Vec<PortGrowthRule>,
    /// Size class (2 in the constructor; the port-count query tests the bit for this class in the
    /// mask).
    pub size: u32,
    /// A list of lists of floats.
    pub table: Vec<Vec<f32>>,
}

impl Default for PortTypeConfig {
    /// Defaults: the config id is 0, the index is -1, the remaining fields are zero, and one further field is 2.
    fn default() -> Self {
        PortTypeConfig {
            f8: 0,
            index: -1,
            rule_count: 0,
            efficiency_threshold: 0.0,
            rules: Vec::new(),
            size: 2,
            table: Vec::new(),
        }
    }
}

/// Property IDs that `load_configuration` reads from the port type exemplar, in the order it asks for them.
pub const PROP_PORT_RULE_COUNT: u32 = 0xca27_1780;
pub const PROP_PORT_RULE_LOT_CONFIGURATIONS: u32 = 0xca27_1781;
pub const PROP_PORT_RULE_COSTS: u32 = 0xca27_1783;
pub const PROP_PORT_RULE_TRIPS: u32 = 0xca27_1784;
pub const PROP_PORT_RULE_UPGRADE_COSTS: u32 = 0xca27_1786;
pub const PROP_PORT_EFFICIENCY_THRESHOLD: u32 = 0xca27_1785;
pub const PROP_PORT_SIZE: u32 = 0xca27_1787;
pub const PROP_PORT_TABLE_ROWS: u32 = 0xca27_1788;
pub const PROP_PORT_TABLE_COLUMNS: u32 = 0xca27_1789;
pub const PROP_PORT_TABLE: u32 = 0xca27_1800;
/// Threshold values are percentages, so they are scaled by 0.01 to get a fraction.
const PERCENT_TO_FRACTION: f32 = 0.01;

/// Entry `i` of an array property's values; past the end, the default (see `LoadConfiguration`).
fn ref_at<T: Copy + Default>(values: &[T], i: u32) -> T {
    values.get(i as usize).copied().unwrap_or_default()
}

impl PortTypeConfig {
    /// Loads the configuration from the exemplar's properties. The `index` is set first. Without the rule count property the result is false and nothing else is read.
    /// Otherwise it reads the four rule arrays (lot configurations, costs, trips, upgrade costs). All four are requested before any is checked. If all are present the result is true and `rule_count` rules are appended to the rule list (never cleared); otherwise the result is false.
    /// Either way it then reads the threshold (a float, scaled by 0.01), the utilisation byte (low byte only), and the table's row and column counts (bytes). When both counts are nonzero and the table holds rows * columns floats, the table is filled with rows × columns of them, row by row.
    /// Every value is read through the property's mutable value getter.
    /// Rule arrays are read with their counts checked, so entries past the end of a shorter array read as 0.
    pub fn load_configuration(&mut self, index: i32, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        let h = holder.expect("LoadConfiguration(nullptr) (the original dereferences it)");
        let (mut columns, mut rows) = (0u8, 0u8);
        self.index = index;
        let Some(p) = h.get_property(PROP_PORT_RULE_COUNT) else { return false };
        p.get_property_value_mut().get_val_uint32(&mut self.rule_count);
        let lots = h.get_property(PROP_PORT_RULE_LOT_CONFIGURATIONS);
        let costs = h.get_property(PROP_PORT_RULE_COSTS);
        let trips = h.get_property(PROP_PORT_RULE_TRIPS);
        let upgrades = h.get_property(PROP_PORT_RULE_UPGRADE_COSTS);
        let mut result = false;
        if let (Some(lots), Some(costs), Some(trips), Some(upgrades)) = (lots, costs, trips, upgrades) {
            let v = lots.get_property_value_mut();
            let lots = v.uint32_values();
            let v = costs.get_property_value_mut();
            let costs = v.sint64_values();
            let v = trips.get_property_value_mut();
            let trips = v.uint32_values();
            let v = upgrades.get_property_value_mut();
            let upgrades = v.sint64_values();
            result = true;
            if self.rule_count != 0 {
                let mut i = 0u32;
                loop {
                    self.rules.push(PortGrowthRule {
                        index: i,
                        lot_configuration_id: ref_at(&lots, i),
                        cost: ref_at(&costs, i),
                        trips: ref_at(&trips, i),
                        upgrade_cost: ref_at(&upgrades, i),
                    });
                    i = i.wrapping_add(1);
                    if self.rule_count <= i {
                        break;
                    }
                }
            }
        }
        if let Some(p) = h.get_property(PROP_PORT_EFFICIENCY_THRESHOLD) {
            let v = p.get_property_value_mut();
            let mut percent = 0.0f32;
            v.get_val_float32(&mut percent);
            self.efficiency_threshold = percent * PERCENT_TO_FRACTION;
        }
        if let Some(p) = h.get_property(PROP_PORT_SIZE) {
            let mut low = self.size.trunc::<u8>();
            p.get_property_value_mut().get_val_uint8(&mut low);
            self.size = (self.size & 0xffff_ff00) | u32::from(low);
        }
        if let Some(p) = h.get_property(PROP_PORT_TABLE_ROWS) {
            p.get_property_value_mut().get_val_uint8(&mut rows);
        }
        if let Some(p) = h.get_property(PROP_PORT_TABLE_COLUMNS) {
            p.get_property_value_mut().get_val_uint8(&mut columns);
        }
        if rows == 0 || columns == 0 {
            return result;
        }
        let Some(p) = h.get_property(PROP_PORT_TABLE) else { return result };
        let v = p.get_property_value_mut();
        let values = v.float32_values();
        if (i32::from(columns) * i32::from(rows)).cast_unsigned() != v.get_count() {
            return result;
        }
        let (rows, columns) = (rows as usize, columns as usize);
        self.table.resize(rows, Vec::new());
        for (r, row) in self.table.iter_mut().enumerate() {
            row.resize(columns, 0.0);
            row.copy_from_slice(&values[r * columns..(r + 1) * columns]);
        }
        result
    }
}

impl PortTypeConfigView for PortTypeConfig {
    fn growth_rule_count(&self) -> u32 {
        self.rule_count
    }
    /// `rules[index].trips`, the trip capacity of the rule; the original game does not check the
    /// index.
    fn growth_rule_trips(&self, index: u32) -> u32 {
        self.rules[index as usize].trips
    }
}

// ---------------------------------------------------------------- PortDeveloperImpl

/// The pure slots of PortDeveloperImpl and the virtual calls it makes on itself, implemented by
/// the derived class (AirportDeveloper, SeaportDeveloper).
pub trait PortDeveloperHost {
    /// The base subobject.
    fn port_base(&self) -> &PortDeveloperImpl;
    /// `this + 8` of the base as MessageTarget2Interface (`AddAgent`, `AddNotification`).
    fn as_message_target(&self) -> TargetRef;

    framework::delegate! { to self.port_base();
        /// Average efficiency of the lots, used by the monthly simulation.
        fn get_avg_efficiency(&self) -> f32;
        /// Number of ports for the given sizes and stages; the by-size count calls this.
        fn get_num_ports(&self, sizes: i32, stages: i32) -> i32;
    }
    framework::delegate! { to self.port_base(), hooks self;
        /// Final release step, called by the release operation.
        fn final_release(&self) -> u32;
    }
    /// Trip count for a port lot; the derived class must provide it.
    fn get_trips_for_port(&self, lot: &PortLot) -> u32;
    /// Called when a port lot changes stage; the derived class must provide it.
    fn on_stage_change(&self, lot: &PortLotRef);
    /// Called when a new port lot is created; the derived class must provide it.
    fn on_new_lot_created(&self, lot: &PortLotRef);
    /// Sends the advisor message about an upgrade of a port lot; the derived class must provide it.
    fn send_advisor_upgrade_message(&self, lot: &PortLotRef);
    /// Runs the monthly tick; the derived class must provide it.
    fn do_monthly_tick(&self);
    /// Updates the budget; the derived class must provide it.
    fn update_budget(&self);
    /// Allocated funding is a 64-bit signed amount, converted to float in the monthly simulation.
    fn get_allocated_funding(&self) -> i64;
}

/// The config index a save holds for an orphan port lot: past any loaded config, so `read` leaves
/// the lot without one again.
const ORPHAN_CONFIG_INDEX: u16 = u16::MAX;

/// Interface handle returned by `query_interface`: the message target or serializable subobject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortDeveloperFace {
    /// IID 1 (Object) and 0x4a2c4e69 (PortDeveloperInterface): `this`.
    PortDeveloper,
    /// 0x452294aa: `this + 8`.
    MessageTarget,
    /// 0xe4fda3d4: `this + 0x10`.
    Serializable,
}

/// Adapter so `cPortLot::IsGrowthTriggered` reaches slot 17 of the derived class.
struct Virt<'a, H: ?Sized>(&'a H);

impl<H: PortDeveloperHost + ?Sized> PortDeveloperVirtuals for Virt<'_, H> {
    fn get_trips_for_port(&self, lot: &PortLot) -> u32 {
        self.0.get_trips_for_port(lot)
    }
}

/// Plain-data members of [`PortDeveloperImpl`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortDeveloperState {
    /// Whether the tunables have been read.
    pub tunables_read: bool,
    /// Whether initialization has run.
    pub initialized: bool,
    /// Reference count.
    pub ref_count: u32,
    /// Instance of the tunables exemplar (set by the derived constructor; used when reading and
    /// writing).
    pub tuning_instance: u32,
    /// Number of port types (the count of the 0x8a270fc3 property).
    pub type_count: i32,
    /// Zone type of the port lots (`int`; reading stores the u16 it reads, writing saves the low 16
    /// bits).
    /// The constructor does not initialize this field or the next few after it: 0 here.
    pub zone_type: i32,
    /// History ID for recording history data (set by the derived class).
    pub history_id: u32,
    /// Occupant group asked of inserted buildings when a message arrives (-1 in the constructor).
    pub occupant_group: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<PortDeveloperState>();
};

plain_state_accessors!(PortDeveloperImpl, st, {
    tunables_read / put_tunables_read: bool,
    initialized / put_initialized: bool,
    ref_count / put_ref_count: u32,
    tuning_instance / put_tuning_instance: u32,
    type_count / put_type_count: i32,
    zone_type / put_zone_type: i32,
    history_id / put_history_id: u32,
    occupant_group / put_occupant_group: u32,
});

/// PortDeveloperImpl (sizeof 0xb0).
pub struct PortDeveloperImpl {
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<PortDeveloperState>,
    /// Message server handle; initialization takes a reference to it.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// Zone manager handle.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// Lot manager handle.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// City handle.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Budget simulator handle.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// A list of port lots.
    pub lots: RefCell<Vec<PortLotRef>>,
    /// A list of port type configurations.
    pub configs: RefCell<Vec<Rc<PortTypeConfig>>>,
    /// A list of numbers: the exemplar instance of each port type.
    pub type_instances: RefCell<Vec<u32>>,
}

/// `SL::spMS2` (`ctx().try_ms2()`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The tunables exemplar with its property holder interface.
type PortExemplar = (Rc<dyn ResExemplarInterface>, Option<Rc<dyn PropertyHolderInterface>>);

/// The exemplar of the tunables (`SL::spRM->GetResource(key, 0xa52160f5)`) and its
/// cISCPropertyHolder (slot 6). `None` when `GetResource` fails. A null `SL::spRM` crashes the
/// original (no check).
fn port_exemplar(instance: u32) -> Option<PortExemplar> {
    let key = PersistResourceKey { type_id: PORT_EXEMPLAR_TYPE, group_id: PORT_EXEMPLAR_GROUP, instance_id: instance };
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not check)");
    let ex = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())?;
    let holder = ex.as_isc_property_holder();
    Some((ex, holder))
}

/// The occupant in a message's `Object` slot.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

fn same_lot(a: Option<&Rc<dyn LotInterface>>, b: Option<&Rc<dyn LotInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

impl Default for PortDeveloperImpl {
    fn default() -> Self {
        Self::new()
    }
}

impl PortDeveloperImpl {
    /// Creates an empty developer: all state zeroed, the type index set to -1, and no lots.
    pub fn new() -> Self {
        PortDeveloperImpl {
            ms2: RefCell::new(None),
            zone_manager: RefCell::new(None),
            lot_manager: RefCell::new(None),
            city: RefCell::new(None),
            budget_sim: RefCell::new(None),
            st: RefCell::new(PortDeveloperState {
                tunables_read: false,
                initialized: false,
                ref_count: 0,
                tuning_instance: 0,
                type_count: 0,
                zone_type: 0,
                history_id: 0,
                occupant_group: u32::MAX,
            }),
            lots: RefCell::new(Vec::new()),
            configs: RefCell::new(Vec::new()),
            type_instances: RefCell::new(Vec::new()),
        }
    }

    /// The i-th lot of the list (`None` past the end): iteration re-reads the list each step, so
    /// a lot appended by a callback is visited, as with the original's `std::list`.
    fn lot_at(&self, i: usize) -> Option<PortLotRef> {
        self.lots.borrow().get(i).cloned()
    }

    /// The port type config the lot points at: one of `configs`. The original
    /// dereferences the pointer without a check.
    pub fn config_of(&self, lot: &PortLot) -> Rc<PortTypeConfig> {
        self.try_config_of(lot).expect("port lot without a type config of this developer")
    }

    /// The port type config the lot points at, or `None` for an orphan lot: one whose config is
    /// unset (a save naming a port type index the loaded exemplars do not have) or is not one of
    /// `configs`. Callers skip orphans instead of dereferencing them.
    pub fn try_config_of(&self, lot: &PortLot) -> Option<Rc<PortTypeConfig>> {
        let p = Rc::as_ptr(lot.config.as_ref()?).cast::<()>();
        self.configs.borrow().iter().find(|k| Rc::as_ptr(k).cast::<()>() == p).cloned()
    }

    /// Adds a reference and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count().wrapping_add(1);
        self.put_ref_count(n);
        n
    }

    /// Releases a reference. While the count is at least 2 it is decremented and returned. Otherwise final release runs through the host and 0 is returned, leaving the count unchanged.
    pub fn release(&self, this: &(impl PortDeveloperHost + ?Sized)) -> u32 {
        let n = self.ref_count().cast_signed();
        if n >= 2 {
            self.put_ref_count((n - 1).cast_unsigned());
            return (n - 1).cast_unsigned();
        }
        this.final_release();
        0
    }

    /// Returns the class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PORT_DEVELOPER
    }

    /// Returns the subobject for the requested interface ID, adding a reference on success. The derived type wraps it into a shared pointer.
    pub fn query_interface(&self, iid: u32) -> Option<PortDeveloperFace> {
        let face = match iid {
            IID_IGZ_SERIALIZABLE => PortDeveloperFace::Serializable,
            IID_IGZ_MESSAGE_TARGET2 => PortDeveloperFace::MessageTarget,
            1 | IID_PORT_DEVELOPER => PortDeveloperFace::PortDeveloper,
            _ => return None,
        };
        self.add_ref();
        Some(face)
    }

    /// Loads the exemplar at `index` into a new type config and appends it to the configs. The load result is ignored. Returns true, or false if the exemplar cannot be fetched.
    pub fn load_lot_configuration(&self, index: i32) -> bool {
        let instance = self.type_instances.borrow()[index.cast_unsigned() as usize];
        let Some((ex, holder)) = port_exemplar(instance) else { return false };
        let mut cfg = PortTypeConfig::default();
        cfg.load_configuration(index, holder.as_ref());
        self.configs.borrow_mut().push(Rc::new(cfg));
        drop(ex);
        true
    }

    /// Reads the tunables once, and only when an exemplar instance is available (otherwise the flag stays unset).
    /// Fills the type instances and type count from the instance-ID property when it is present, then loads a config for each type whether or not the property was found.
    pub fn read_tunable_vars(&self) {
        if self.tunables_read() {
            return;
        }
        let instance = self.tuning_instance();
        if instance == 0 {
            return;
        }
        if let Some((ex, holder)) = port_exemplar(instance) {
            let holder = holder.expect("AsISCPropertyHolder null (the original does not check)");
            if let Some(prop) = holder.get_property(PROP_PORT_TYPE_IDS) {
                let var = prop.get_property_value_mut();
                let data = var.uint32_values();
                let n = var.get_count().cast_signed();
                self.put_type_count(n);
                if n > 0 {
                    let mut i = 0;
                    loop {
                        let v = data.get(i.wrap::<usize>()).copied().unwrap_or_default();
                        self.type_instances.borrow_mut().push(v);
                        i += 1;
                        if i >= self.type_count() {
                            break;
                        }
                    }
                }
            }
            drop(ex);
            let mut i = 0;
            while i < self.type_count() {
                self.load_lot_configuration(i);
                i += 1;
            }
        }
        self.put_tunables_read(true);
    }

    /// Initialises the developer once. Reads the tunables and registers an agent named `PortDeveloperImpl` with the simulator.
    /// Acquires the city, zone manager, lot manager and budget simulator, adding a reference to each that is still unset, without a null check.
    /// If no message server is set yet, acquires it and subscribes to its three notifications.
    pub fn init(&self, this: &(impl PortDeveloperHost + ?Sized)) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        self.read_tunable_vars();
        let target = this.as_message_target();
        let sim = ctx().simulator();
        sim.add_agent(Some(&target), 6, &EngineString::from_str("cSC4PortDeveloper"), 2);
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.zone_manager.borrow().is_none() {
            *self.zone_manager.borrow_mut() = Some(ctx().zone_manager());
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = Some(ctx().lot_manager());
        }
        if self.budget_sim.borrow().is_none() {
            *self.budget_sim.borrow_mut() = Some(ctx().budget_sim());
        }
        if self.ms2.borrow().is_some() {
            return true;
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original AddRefs it)");
        *self.ms2.borrow_mut() = Some(ms2.clone());
        SUBSCRIPTIONS.add(&*ms2, &target);
        true
    }

    /// Shuts down after init. Removes the three notifications and releases the message server.
    /// Fetches each lot (the pending lookup still runs), deletes it, and clears the list. Deletes the configs.
    /// Releases the budget, lot manager, zone manager and city in that order, then removes the agent from the city's simulator.
    pub fn shutdown(&self, this: &(impl PortDeveloperHost + ?Sized)) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        let target = this.as_message_target();
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            SUBSCRIPTIONS.remove(&*ms2, &target);
            *self.ms2.borrow_mut() = None;
        }
        let lots = std::mem::take(&mut *self.lots.borrow_mut());
        for lot in lots {
            let _ = lot.borrow().get_lot();
            drop(lot);
        }
        let configs = std::mem::take(&mut *self.configs.borrow_mut());
        drop(configs);
        self.budget_sim.borrow_mut().take();
        self.lot_manager.borrow_mut().take();
        self.zone_manager.borrow_mut().take();
        self.city.borrow_mut().take();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&target));
        }
        true
    }

    /// Final release runs shutdown, then drops the last shared reference.
    pub fn final_release(&self, this: &(impl PortDeveloperHost + ?Sized)) -> u32 {
        self.shutdown(this);
        0
    }

    /// Writes the state: version 1 (u16), exemplar instance (u32), zone type (u16), and lot count (u16, list size truncated).
    /// With a nonzero count, each lot writes its stage (u32), config index (u16), and cell x and z (s16). Stream results are ignored.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(1);
        os.set_uint32(self.tuning_instance());
        os.set_uint16(self.zone_type().trunc::<u16>());
        let n = self.lots.borrow().len().trunc::<u16>();
        os.set_uint16(n);
        if n == 0 {
            return true;
        }
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let l = pl.borrow();
            os.set_uint32(l.stage);
            // An orphan lot is written with an index no config has, so it loads back as an orphan.
            let index = self.try_config_of(&l).map_or(ORPHAN_CONFIG_INDEX, |c| c.index.trunc::<u16>());
            os.set_uint16(index);
            os.set_sint16(l.cell_x);
            os.set_sint16(l.cell_y);
            i += 1;
        }
        true
    }

    /// Reads the state. Returns false unless the version is 1. Then reads the exemplar instance, zone type (u16) and count, and loads the tunables if not yet read.
    /// Then reads each lot with a pending lookup and a value of 1.0: stage, config index (looked up in configs, `None` past the end), and cell x and z. Each lot is appended to the list.
    pub fn read_checked(&self, is: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 1 {
            return Err(::av_lib::load_save_help::LoadError::UnsupportedVersion {
                expected: 1,
                got: u32::from(version),
            });
        }
        let mut inst = self.tuning_instance();
        is.get_uint32(&mut inst);
        self.put_tuning_instance(inst);
        let mut zt = 0u16;
        is.get_uint16(&mut zt);
        self.put_zone_type(i32::from(zt));
        let mut count = 0u16;
        is.get_uint16(&mut count);
        if !self.tunables_read() {
            self.read_tunable_vars();
        }
        for _ in 0..count {
            let mut pl = PortLot::default();
            pl.lot_pending.set(true);
            is.get_uint32(&mut pl.stage);
            let mut idx = 0u16;
            is.get_uint16(&mut idx);
            pl.config = self.configs.borrow().get(idx as usize).map(|c| c.clone() as Rc<dyn PortTypeConfigView>);
            is.get_sint16(&mut pl.cell_x);
            is.get_sint16(&mut pl.cell_y);
            self.lots.borrow_mut().push(Rc::new(RefCell::new(pl)));
        }
        Ok(())
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(&self, is: &dyn IStream) -> bool {
        self.read_checked(is).is_ok()
    }

    /// Zeroes both outputs. For the port lot matching `lot`, sets the trips (from the host) and the stage's capacity, with trips clamped to capacity. Returns true when found.
    pub fn get_port_usage_values(
        &self,
        this: &(impl PortDeveloperHost + ?Sized),
        lot: Option<&Rc<dyn LotInterface>>,
        trips: &mut u32,
        capacity: &mut u32,
    ) -> bool {
        *capacity = 0;
        *trips = 0;
        let mut found = false;
        if let Some(lot) = lot {
            let mut i = 0;
            while let Some(pl) = self.lot_at(i) {
                let l = pl.borrow();
                let got = l.get_lot();
                if same_lot(got.as_ref(), Some(lot)) {
                    // An orphan lot has no capacity and no trips.
                    if let Some(cfg) = self.try_config_of(&l) {
                        *trips = this.get_trips_for_port(&l);
                        *capacity = cfg.rules[l.stage as usize].trips;
                    }
                    found = true;
                    break;
                }
                i += 1;
            }
        }
        if *trips > *capacity {
            *trips = *capacity;
        }
        found
    }

    /// With a message server, sends a standard message of type 0x89efa536 with data1 = `id` and data2 = `value`.
    pub fn record_history_data(&self, id: u32, value: u32) {
        let Some(ms2) = self.ms2.borrow().clone() else { return };
        ms2.send(&msg::RecordHistoryData { history_id: id, value: value.cast_signed() });
    }

    /// Monthly simulation. With lots, the funding ratio is allocated funding divided by the total stage costs, as floats.
    /// For each lot whose condition is not 1: the efficiency is 1.0 with no trips, otherwise 1 - trips / (capacity * ratio), and 0.0 when capacity is <= 0 or exceeded. The usage is trips / capacity, clamped, and is applied to the demand simulator as an occupant effect update (building type, old, new).
    /// The condition becomes 2 when efficiency is at or below the threshold and the lot is older than 90 days, or when there is no funding and it is older than 90 days. Otherwise it is 0.
    /// For states 1, 3 and 4 the growth test runs. The first trigger sends the advisor upgrade message.
    /// Finally records the average efficiency × 100, rounded to nearest even, as history.
    pub fn do_monthly_simulation(&self, this: &(impl PortDeveloperHost + ?Sized)) {
        if self.lots.borrow().is_empty() {
            return;
        }
        let allocated = this.get_allocated_funding();
        if !self.lots.borrow().is_empty() {
            let mut sum: i64 = 0;
            let mut i = 0;
            while let Some(pl) = self.lot_at(i) {
                let l = pl.borrow();
                if let Some(cfg) = self.try_config_of(&l) {
                    sum = sum.wrapping_add(cfg.rules[l.stage as usize].cost);
                }
                i += 1;
            }
            let ratio = allocated.to_f32_lossy() / sum.to_f32_lossy();
            let demand = ctx().try_demand_sim();
            let mut upgrade_sent = false;
            let mut i = 0;
            while let Some(pl) = self.lot_at(i) {
                i += 1;
                // Orphan lots (no type config) are left out of the monthly pass.
                let Some(cfg) = self.try_config_of(&pl.borrow()) else { continue };
                let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
                let state = lot.get_state().0;
                if lot.get_condition().0 == 1 {
                    continue;
                }
                let trips = this.get_trips_for_port(&pl.borrow());
                let mut eff = 1.0f32;
                if trips != 0 {
                    let cap = cfg.rules[pl.borrow().stage as usize].trips.to_f32_lossy() * ratio;
                    let t = trips.to_f32_lossy();
                    eff = if !(cap <= 0.0) && !(t > cap) { 1.0f32 - t / cap } else { 0.0 };
                }
                pl.borrow_mut().scale = eff;
                let (mut used, mut capacity) = (0u32, 0u32);
                self.get_port_usage_values(this, Some(&lot), &mut used, &mut capacity);
                let usage = used.to_f32_lossy() / capacity.to_f32_lossy();
                let demand = demand.as_ref().expect("SL::spDemandSim null (the original does not check)");
                // `old` is the usage stored by the last pass. After a stage swap the original moves it to the
                // new stage's building type here; when a mod answers `PortStageSwap` yes, `swap_lot` already
                // retired it under the old type and cleared it.
                apply_stage_effect(&**demand, lot.get_building_type(false).cast_unsigned(), &pl, usage);
                let condition = if cfg.efficiency_threshold >= eff
                    && lot.get_days_since_last_state_change().cast_unsigned() >= 91
                {
                    2
                } else if allocated > 0 {
                    0
                } else if lot.get_days_since_last_state_change().cast_unsigned() > 90 {
                    2
                } else {
                    0
                };
                lot.set_condition(Lot_BuildingCondition(condition));
                if state <= 4 && (0x1au32 >> state) & 1 != 0 {
                    let triggered = pl.borrow().is_growth_triggered(&Virt(this));
                    if !upgrade_sent && triggered {
                        this.send_advisor_upgrade_message(&pl);
                        upgrade_sent = true;
                    }
                }
            }
        }
        let id = self.history_id();
        let eff = this.get_avg_efficiency();
        let value = (eff * 100.0f32 + 12582912.0f32).to_bits().wrapping_add(0xb4c0_0000);
        self.record_history_data(id, value);
    }

    /// Removes a port lot's demand effect by taking its usage back to zero.
    /// Places zone type 0 over the lot's whole bounding rect via the zone manager, removes the lot from the list, deletes it, and updates the budget.
    pub fn remove_lot(&self, this: &(impl PortDeveloperHost + ?Sized), pl: &PortLotRef) {
        let lot = pl.borrow().get_lot();
        let demand = ctx().demand_sim();
        let building_type = lot
            .as_ref()
            .expect("cPortLot::GetLot null (GetBuildingType is called before the test)")
            .get_building_type(false);
        retire_stage_effect(&*demand, building_type.cast_unsigned(), pl);
        if let Some(lot) = lot.as_ref() {
            let mut rect = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut rect);
            let width = (rect.x2.wrapping_add(1)).wrapping_sub(rect.x1).cast_unsigned();
            let height = (rect.y2.wrapping_add(1)).wrapping_sub(rect.y1).cast_unsigned();
            let words = (height >> 5) + 1 - u32::from((height & 31) < 1);
            // This struct has no vtable pointer field.
            let mut region = CellRegion::<i32> {
                bounds: rect,
                unused_10: 0,
                width,
                height,
                row_word_count: words,
                rows: vec![vec![u32::MAX; words as usize]; width as usize],
            };
            let zm = self.zone_manager.borrow().clone().expect("this+0x30 null (the original does not check)");
            zm.place_zone(&mut region, 0, true, true, false, true, false, None, None, None);
        }
        self.lots.borrow_mut().retain(|x| !Rc::ptr_eq(x, pl));
        this.update_budget();
    }

    /// Finds the first port lot whose lot is at the same cell as `lot`.
    pub fn find_port_lot(&self, lot: &dyn LotInterface) -> Option<PortLotRef> {
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let l = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
            let (mut lx, mut lz) = (0i32, 0i32);
            l.get_location(&mut lx, &mut lz);
            if lx == x && lz == z {
                return Some(pl);
            }
            i += 1;
        }
        None
    }

    /// Handles a lot's state change. Only for the new state 5 and a lot whose configuration fits the zone type: its port lot is removed, unless the lot is being swapped, in which case the swap flag is cleared instead.
    pub fn do_lot_state_changed(
        &self,
        this: &(impl PortDeveloperHost + ?Sized),
        lot: Option<&Rc<dyn LotInterface>>,
        _old: Lot_HabitationState,
        new: Lot_HabitationState,
    ) {
        let Some(lot) = lot else { return };
        if new.0 != 5 {
            return;
        }
        let Some(cfg) = lot.get_lot_configuration() else { return };
        if !cfg.is_compatible_with_zone_type(self.zone_type()) {
            return;
        }
        let Some(pl) = self.find_port_lot(&**lot) else { return };
        if pl.borrow().swapped.trailing_zeros() >= 8 {
            self.remove_lot(this, &pl);
            return;
        }
        pl.borrow_mut().swapped &= !0xff;
    }

    /// Handles a newly inserted lot. For a lot whose configuration is at growth stage 1, a new port lot is created on it (reference added, cell taken from its location).
    /// The first port type with rules whose stage-0 lot configuration matches the lot takes it: it is appended, the budget is updated, and the new-lot notification is sent. Otherwise the port lot is deleted.
    pub fn do_lot_inserted(&self, this: &(impl PortDeveloperHost + ?Sized), lot: &Rc<dyn LotInterface>) {
        let Some(cfg) = lot.get_lot_configuration() else { return };
        if cfg.get_growth_stage().trunc::<u8>() != 1 {
            return;
        }
        let mut pl = PortLot::default();
        let (mut x, mut z) = (0i32, 0i32);
        lot.get_location(&mut x, &mut z);
        *pl.lot.get_mut() = Some(lot.clone());
        pl.cell_x = x.trunc::<i16>();
        pl.cell_y = z.trunc::<i16>();
        let id = cfg.get_id();
        let n = i64::from(self.type_count());
        let mut i = 0i64;
        while i < n {
            let c = self.configs.borrow()[i.wrap::<usize>()].clone();
            if c.rule_count != 0 && c.rules[0].lot_configuration_id.cast_signed() == id {
                pl.config = Some(c as Rc<dyn PortTypeConfigView>);
                let pl = Rc::new(RefCell::new(pl));
                self.lots.borrow_mut().push(pl.clone());
                this.update_budget();
                this.on_new_lot_created(&pl);
                return;
            }
            i += 1;
        }
        drop(pl);
    }

    /// Handles messages: a lot state change (lot from the message's unknown interface, new state from data2), a new month (monthly tick, then monthly simulation), an occupant inserted (a building in the developer's group without the skip property, lot inserted on its lot), and load finished (lot fetched for every port lot). Always returns true.
    pub fn do_message(&self, this: &(impl PortDeveloperHost + ?Sized), msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::LotStateChanged(m) => {
                let _ = msg.get_data(1);
                let new = m.data2;
                assert!(msg.get_unknown().is_some(), "GetIGZUnknown null (the original calls InterfaceLookup on it)");
                // The interface lookup (0xe818fced) of the Object
                if let Some(lot) = framework::message2::take_unknown::<dyn LotInterface>(&**msg) {
                    self.do_lot_state_changed(
                        this,
                        Some(&lot),
                        Lot_HabitationState(0),
                        Lot_HabitationState(new),
                    );
                }
            }
            msg::GraphsView(_) => {
                this.do_monthly_tick();
                self.do_monthly_simulation(this);
            }
            msg::OccupantInserted(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original dereferences it)");
                let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not check)");
                if !holder.has_property(PROP_SKIP_OCCUPANT)
                    && occ.get_type() == OCCUPANT_TYPE_BUILDING
                    && occ.is_occupant_group(self.occupant_group())
                {
                    let lm = self.lot_manager.borrow().clone().expect("this+0x38 null (the original does not check)");
                    if let Some(lot) = lm.get_occupant_lot(Some(&occ)) {
                        self.do_lot_inserted(this, &lot);
                    }
                }
            }
            msg::CityPostInit(_) => {
                let mut i = 0;
                while let Some(pl) = self.lot_at(i) {
                    let _ = pl.borrow().get_lot();
                    i += 1;
                }
            }
            _ => {}
        });
        true
    }

    /// Returns the sum of the stage costs.
    pub fn get_required_budget(&self) -> i64 {
        let mut sum: i64 = 0;
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let l = pl.borrow();
            if let Some(cfg) = self.try_config_of(&l) {
                sum = sum.wrapping_add(cfg.rules[l.stage as usize].cost);
            }
            i += 1;
        }
        sum
    }

    /// Average efficiency is 1.0 with no lots. Otherwise it is the sum of the lots' efficiencies divided by the count.
    pub fn get_avg_efficiency(&self) -> f32 {
        let n = self.lots.borrow().len() as u64;
        if n == 0 {
            return 1.0;
        }
        let count = n.to_f32_lossy();
        let mut sum = 0.0f32;
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            sum += pl.borrow().scale;
            i += 1;
        }
        sum / count
    }

    /// Swaps a lot. The lot is demolished and a new one is created on the same rect and facing, with width and depth as bytes and configuration `lot_config_id`. The configuration is set, the zone type updated, and a default lot constructed.
    /// The port lot is flagged as swapping and points at the new lot. Returns the construction result (false if creating the lot failed).
    /// The demand effects are left alone: the next monthly simulation removes the stored usage under the new stage's building type, so the old type keeps its jobs and cap relief and the new type starts negative.
    /// The decision site [`framework::extension::decide::Site::PortStageSwap`] answers it when a mod subscribed (the original's answer is no) by retiring the old stage's effect under the old lot's building type first ([`crate::extension::port_stage_swap_retires`]).
    pub fn swap_lot(&self, pl: &PortLotRef, lot_config_id: u32) -> bool {
        let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        let old_building_type = lot.get_building_type(false).cast_unsigned();
        let stage = pl.borrow().stage;
        if crate::extension::port_stage_swap_retires(old_building_type, lot_config_id, stage) {
            retire_stage_effect(&*ctx().demand_sim(), old_building_type, pl);
        }
        let lcm = ctx().lot_configuration_manager();
        let lot_cfg = lcm.get_lot_configuration(lot_config_id);
        let bds = ctx().building_development_sim();
        let dev = bds.get_lot_developer().expect("GetLotDeveloper null (the original AddRefs it)");
        {
            let mut l = pl.borrow_mut();
            l.swapped = (l.swapped & !0xff) | 1;
        }
        let facing = lot.get_facing();
        let mut rect = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut rect);
        let (x, z) = (rect.x1, rect.y1);
        let w = 1i32.wrapping_sub(x).wrapping_add(rect.x2);
        let h = 1i32.wrapping_sub(z).wrapping_add(rect.y2);
        dev.start_demolish_lot(Some(&lot));
        dev.end_demolish_lot(Some(&lot));
        *pl.borrow().lot.borrow_mut() = None;
        drop(lot);
        let mut new_lot: Option<Rc<dyn LotInterface>> = None;
        let lm = self.lot_manager.borrow().clone().expect("this+0x38 null (the original does not check)");
        let ok = lm.create_lot(x, z, i32::from(w.trunc::<u8>()), i32::from(h.trunc::<u8>()), facing, &mut new_lot);
        if !ok {
            return false;
        }
        let new_lot = new_lot.expect("CreateLot succeeded with a null lot (the original dereferences it)");
        *pl.borrow().lot.borrow_mut() = Some(new_lot.clone());
        new_lot.set_lot_configuration(lot_cfg.as_ref());
        new_lot.update_zone_type();
        dev.construct_default_lot(Some(&new_lot), lot_cfg.as_ref(), 0, true)
    }

    /// `GrowPortsToNextStage()`: every port lot whose growth is triggered and that has a next stage is swapped to that stage's lot configuration. On success the stage advances (if still in range), the stage's upgrade cost is withdrawn, then `OnStageChange` and `UpdateBudget` run. Returns true.
    pub fn grow_ports_to_next_stage(&self, this: &(impl PortDeveloperHost + ?Sized)) -> bool {
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            i += 1;
            // Orphan lots (no type config) never grow.
            let Some(cfg) = self.try_config_of(&pl.borrow()) else { continue };
            let triggered = pl.borrow().is_growth_triggered(&Virt(this));
            if !triggered {
                continue;
            }
            let next = pl.borrow().stage.wrapping_add(1);
            if next >= cfg.rule_count {
                continue;
            }
            let rule = cfg.rules[next as usize];
            if !self.swap_lot(&pl, rule.lot_configuration_id) {
                continue;
            }
            {
                let mut l = pl.borrow_mut();
                let n = l.stage.wrapping_add(1);
                if n < cfg.rule_count {
                    l.stage = n;
                }
            }
            let budget = self.budget_sim.borrow().clone().expect("this+0x48 null (the original does not check)");
            budget.withdraw_funds(rule.upgrade_cost);
            this.on_stage_change(&pl);
            this.update_budget();
        }
        true
    }

    /// `GetNumPortsBySize(size)` calls `get_num_ports` with the size mask `1 << size` and stage mask 31.
    pub fn get_num_ports_by_size(&self, this: &(impl PortDeveloperHost + ?Sized), size: i32) -> i32 {
        this.get_num_ports(1i32.wrapping_shl(size.cast_unsigned()), 31)
    }

    /// Over the lots whose type size is set in `sizes` (bit `size`), sums bit `stage` of `stages`. Shifts use x86 semantics: the count is taken mod 32.
    pub fn get_num_ports(&self, sizes: i32, stages: i32) -> i32 {
        let mut n = 0i32;
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let l = pl.borrow();
            if self.try_config_of(&l).is_some_and(|cfg| sizes.wrapping_shr(cfg.size) & 1 != 0) {
                n = n.wrapping_add(stages.wrapping_shr(l.stage) & 1);
            }
            i += 1;
        }
        n
    }

    /// Returns false with no lots. With one, sets its efficiency and its lot's cell and returns true. With two or more it never terminates, because the search loop has no increment. This is kept deliberately.
    pub fn get_least_efficient_port(&self, eff: &mut Percentage, cell: &mut GridPoint<i32>) -> bool {
        let n = self.lots.borrow().len();
        if n == 0 {
            return false;
        }
        if n > 1 {
            loop {
                std::hint::spin_loop();
            }
        }
        let pl = self.lot_at(0).expect("front of a non-empty list");
        let v = pl.borrow().scale;
        let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        lot.get_location(&mut cell.x, &mut cell.y);
        *eff = Percentage(v);
        true
    }

    /// Appends each port lot's lot to `out`, as a cloned handle.
    pub fn get_all_port_lots(&self, out: &mut Vec<Rc<dyn LotInterface>>) {
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let l = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original AddRefs it)");
            out.push(l);
            i += 1;
        }
    }

    /// The first port lot whose `GetLot` is `lot` (a null lot matches a port lot with no lot, as a
    /// pointer compare would), or `None` when no port lot matches.
    pub fn port_lot(&self, lot: Option<&Rc<dyn LotInterface>>) -> Option<PortLotRef> {
        let mut i = 0;
        while let Some(pl) = self.lot_at(i) {
            let got = pl.borrow().get_lot();
            if same_lot(got.as_ref(), lot) {
                return Some(pl);
            }
            i += 1;
        }
        None
    }

    /// Pushes `event` to the city's advisor system with no payload, holding a reference to the advisor system across the call.
    pub fn send_advisor_message(&self, event: u32) {
        let city = self.city.borrow().clone().expect("this+0x40 null (the original does not check)");
        let adv = city.get_advisor_system().expect("GetAdvisorSystem null (the original AddRefs it)");
        adv.push_event(event.cast_signed(), None);
    }
}

impl Drop for PortDeveloperImpl {
    /// Dropping the port developer releases its `Rc` handles to port lots and type configs, freeing them once no other references remain.
    fn drop(&mut self) {
        self.type_instances.get_mut().clear();
        self.configs.get_mut().clear();
        self.lots.get_mut().clear();
    }
}

/// Monthly demand effect step: updates occupant effects for `building_type` from the previously applied usage to the new `usage`, then records `usage` as the applied usage.
fn apply_stage_effect(demand: &dyn DemandSimulatorInterface, building_type: u32, pl: &PortLotRef, usage: f32) {
    let old = Percentage(f32::from_bits(pl.borrow().f28.trunc::<u32>()));
    demand.update_occupant_effects(building_type, &old, &Percentage(usage));
    let mut l = pl.borrow_mut();
    l.f28 = (l.f28 & !0xffff_ffff) | u64::from(usage.to_bits());
}

/// Removes the demand effect this port lot applied (its stored usage) under `building_type`, then zeroes the stored usage. When a mod answers `PortStageSwap` yes, `swap_lot` also calls this, with the old stage's building type.
fn retire_stage_effect(demand: &dyn DemandSimulatorInterface, building_type: u32, pl: &PortLotRef) {
    let old = Percentage(f32::from_bits(pl.borrow().f28.trunc::<u32>()));
    demand.update_occupant_effects(building_type, &old, &Percentage(0.0));
    pl.borrow_mut().f28 &= !0xffff_ffff;
}

#[cfg(test)]
mod tests_stage_effect;

#[cfg(test)]
mod tests_config;
#[cfg(test)]
mod tests_lots;

/// A port lot whose type config is missing (a save naming a port type the loaded exemplars do not
/// have) is skipped by every query and pass instead of panicking; linked lots keep their values.
#[cfg(test)]
mod tests_orphan_lots {
    use super::*;
    use crate::airport_developer::AirportDeveloper;
    use crate::airport_developer::tests_support::{Rule, TestLot, add_lot, rig};
    use av_testkit::RamSegment;

    const RULES: [Rule; 3] = [(100, 100), (250, 300), (400, 1000)];

    /// Appends a port lot with no config (as `read` leaves one whose index is past the configs).
    fn add_orphan(base: &PortDeveloperImpl, stage: u32) -> PortLotRef {
        let mut pl = PortLot::default();
        pl.stage = stage;
        *pl.lot.borrow_mut() = Some(Rc::new(TestLot) as Rc<dyn LotInterface>);
        let pl = Rc::new(RefCell::new(pl));
        base.lots.borrow_mut().push(pl.clone());
        pl
    }

    #[test]
    fn try_config_of_is_none_for_an_orphan_and_the_config_for_a_linked_lot() {
        let r = rig(1, &RULES, 0, 0);
        let (linked, _) = add_lot(&r, 1, 0);
        let orphan = add_orphan(&r.dev.base, 0);
        assert!(r.dev.base.try_config_of(&orphan.borrow()).is_none());
        let cfg = r.dev.base.try_config_of(&linked.borrow()).expect("linked lot");
        assert!(Rc::ptr_eq(&cfg, &r.cfg));
    }

    /// Behaviour: budget, counts and usage queries skip the orphan and still see the linked lot.
    #[test]
    fn queries_skip_an_orphan_lot() {
        let r = rig(1, &RULES, 0, 0);
        let (_, linked_lot) = add_lot(&r, 2, 0);
        let orphan = add_orphan(&r.dev.base, 1);
        let base = &r.dev.base;
        assert_eq!(base.get_required_budget(), 400);
        assert_eq!(base.get_num_ports(!0, !0), 1);
        let orphan_lot = orphan.borrow().get_lot();
        let (mut trips, mut capacity) = (7, 7);
        assert!(base.get_port_usage_values(&*r.dev, orphan_lot.as_ref(), &mut trips, &mut capacity));
        assert_eq!((trips, capacity), (0, 0), "an orphan has no capacity");
        assert!(base.get_port_usage_values(&*r.dev, Some(&linked_lot), &mut trips, &mut capacity));
        assert_eq!(capacity, 1000);
    }

    /// Behaviour: the monthly pass and the growth pass run past an orphan lot without touching it.
    #[test]
    fn monthly_and_growth_passes_skip_an_orphan_lot() {
        let r = rig(1, &RULES, 0, 0);
        let orphan = add_orphan(&r.dev.base, 0);
        orphan.borrow_mut().scale = 0.5;
        r.dev.base.do_monthly_simulation(&*r.dev);
        assert_eq!(orphan.borrow().scale, 0.5, "the orphan's efficiency is left alone");
        assert!(r.dev.base.grow_ports_to_next_stage(&*r.dev));
        assert_eq!(orphan.borrow().stage, 0);
    }

    /// Behaviour: saving writes an orphan with an index no config has, so it loads back as an
    /// orphan; the linked lot keeps its index.
    #[test]
    fn save_round_trips_an_orphan_lot_as_an_orphan() {
        let r = rig(1, &RULES, 0, 0);
        add_lot(&r, 1, 0);
        add_orphan(&r.dev.base, 2);
        let seg = RamSegment::new();
        assert!(seg.write(&*r.dev, CLSID_AIRPORT, 0, 1));
        let rec = seg.record(CLSID_AIRPORT, 0, 1).unwrap();
        let dev = AirportDeveloper::new();
        dev.base.configs.borrow_mut().push(r.cfg.clone());
        dev.base.put_tunables_read(true);
        let seg = RamSegment::new();
        seg.set_record(CLSID_AIRPORT, 0, 1, rec);
        assert!(seg.read(&*dev, CLSID_AIRPORT, 0, 1));
        let lots = dev.base.lots.borrow();
        assert_eq!(lots.len(), 2);
        assert!(lots[0].borrow().config.is_some());
        assert!(lots[1].borrow().config.is_none());
        assert_eq!(lots[1].borrow().stage, 2);
    }

    const CLSID_AIRPORT: u32 = crate::airport_developer::CLSID_AIRPORT_DEVELOPER;
}
