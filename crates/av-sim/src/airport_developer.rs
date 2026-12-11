//! Airport developer. It adds no members of its own. It uses two slots of the base area that the base never touches: the department budget and the department ID, which only the constructor writes.
//! The base lives in `port_developer.rs`; these slots are reached through [`PortDeveloperHost`].

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::port_developer::{PortDeveloperHost, PortDeveloperImpl, PortLotRef};

/// Class identifier of the airport developer.
pub const CLSID_AIRPORT_DEVELOPER: u32 = 0xaa2049a1;
/// Simulator type of the airport developer.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const SIMULATOR_TYPE_AIRPORT: i32 = 0xea3955c4u32 as i32;
/// Department ID of the airport budget.
pub const AIRPORT_DEPARTMENT_ID: u32 = 0x6a4119f0;
/// Second argument of `CreateDepartmentBudget` (Init, airport and seaport).
pub const PORT_DEPARTMENT_TYPE: u32 = 0xaa369059;
/// Group and instance IDs used to name the airport department.
pub const AIRPORT_DEPARTMENT_NAME: (u32, u32) = (0x6a3ff01c, 0xea493564);
/// Maximum allowed funding percentage for the airport department (1.2).
pub const AIRPORT_MAX_FUNDING: f32 = 1.2;

/// Advisor events of `SendAdvisorUpgradeMessage` (by size class, stage 0 / later stage) and the
/// messages `DoMessage` answers with `GrowPortsToNextStage` (Init registers all six).
pub const MSG_AIRPORT_SMALL_FIRST: u32 = <msg::AirportSmallFirst as MessageId>::ID;
pub const MSG_AIRPORT_SMALL_NEXT: u32 = <msg::AirportSmallNext as MessageId>::ID;
pub const MSG_AIRPORT_MEDIUM_FIRST: u32 = <msg::AirportMediumFirst as MessageId>::ID;
pub const MSG_AIRPORT_MEDIUM_NEXT: u32 = <msg::AirportMediumNext as MessageId>::ID;
pub const MSG_AIRPORT_LARGE_FIRST: u32 = <msg::AirportLargeFirst as MessageId>::ID;
pub const MSG_AIRPORT_LARGE_NEXT: u32 = <msg::AirportLargeNext as MessageId>::ID;
/// The six notifications subscribed on init and removed on shutdown, in order.
pub const AIRPORT_MESSAGES: Subscriptions = subscriptions![
    msg::AirportSmallFirst,
    msg::AirportSmallNext,
    msg::AirportMediumFirst,
    msg::AirportMediumNext,
    msg::AirportLargeFirst,
    msg::AirportLargeNext
];

/// Subnetwork occupant count requested from the traffic simulator on each monthly tick (the first of two counts).
pub const SUBNET_COUNT_A: u32 = 0x3320;
pub const SUBNET_COUNT_B: u32 = 0x3330;

pub(crate) use framework::x86::cvttss2si64 as cvtt_i64;

use framework::cast::*;
pub(crate) use framework::x86::cvttss2si as cvtt_i32;

/// The funding ratio of line item 1 as `UpdateTripCapacity` and `DoMonthlyTick` compute it:
/// 1.0 without the line item or with full expenses <= 0, else `float(current) / float(full)`
/// (both `cvtsi2ssq` of the i64). Current is asked before full (slot 11, then slot 10).
pub(crate) fn funding_ratio(line: Option<&Rc<dyn LineItemInterface>>) -> f32 {
    let Some(line) = line else { return 1.0 };
    let current = line.get_current_expenses();
    let full = line.get_full_expenses();
    if full > 0 { current.to_f32_lossy() / full.to_f32_lossy() } else { 1.0 }
}

/// The department budget slot and the shared bodies of the airport and seaport methods
/// that only differ in their address (`UpdateBudget`, `GetAllocatedFunding`, the usage values and the
/// maintenance cost are byte-identical in both classes).
pub(crate) struct PortBudget {
    /// The department budget interface, with a reference taken by Init and released by Shutdown.
    pub department: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// The department ID the constructor stores (nobody reads it).
    #[allow(dead_code, reason = "the original stores it and never reads it")]
    pub department_id: Cell<u32>,
}

impl PortBudget {
    pub(crate) fn new(department_id: u32) -> Self {
        PortBudget { department: RefCell::new(None), department_id: Cell::new(department_id) }
    }

    /// The department budget, dereferenced without a check by every caller in the original.
    pub(crate) fn dept(&self) -> Rc<dyn DepartmentBudgetInterface> {
        self.department.borrow().clone().expect("this+0x58 null (the original does not check)")
    }

    /// If line item 1 exists, its full expenses are set to the required budget. The line item is held alive across the update.
    pub(crate) fn update_budget(&self, base: &PortDeveloperImpl) {
        let Some(line) = self.dept().get_line_item(1) else { return };
        line.set_full_expenses(base.get_required_budget());
    }

    /// Returns the current expenses of line item 1. There is no null check on the line item.
    pub(crate) fn get_allocated_funding(&self) -> i64 {
        let line = self.dept().get_line_item(1).expect("GetLineItem(1) null (the original does not check)");
        line.get_current_expenses()
    }

    /// Returns the base usage values. When the lot is found and line item 1 has full expenses above zero, the capacity is scaled by current over full expenses, computed in float and converted back to an integer (low 32 bits kept). Trips are then clamped to the capacity.
    pub(crate) fn get_usage_values(
        &self,
        this: &(impl PortDeveloperHost + ?Sized),
        lot: Option<&Rc<dyn LotInterface>>,
        trips: &mut u32,
        capacity: &mut u32,
    ) -> bool {
        let found = this.port_base().get_port_usage_values(this, lot, trips, capacity);
        if !found {
            return found;
        }
        if let Some(line) = self.dept().get_line_item(1) {
            let current = line.get_current_expenses();
            let full = line.get_full_expenses();
            if full > 0 {
                let ratio = current.to_f32_lossy() / full.to_f32_lossy();
                *capacity = cvtt_i64((*capacity).to_f32_lossy() * ratio).trunc::<u32>();
            }
        }
        if *trips > *capacity {
            *trips = *capacity;
        }
        found
    }

    /// Maintenance cost of the port lot's current stage, or zero if the lot is not found. When line item 1 has full expenses above zero, the cost is scaled by current over full expenses.
    pub(crate) fn get_maintenance_cost(&self, base: &PortDeveloperImpl, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        let mut cost = 0i64;
        if let Some(pl) = base.port_lot(lot) {
            let l = pl.borrow();
            cost = base.config_of(&l).rules[l.stage as usize].cost;
        }
        let Some(line) = self.dept().get_line_item(1) else { return cost };
        let current = line.get_current_expenses();
        let full = line.get_full_expenses();
        if full <= 0 {
            return cost;
        }
        let ratio = current.to_f32_lossy() / full.to_f32_lossy();
        cvtt_i64(cost.to_f32_lossy() * ratio)
    }
}

/// AirportDeveloper (sizeof 0xb8).
pub struct AirportDeveloper {
    /// Self handle: `target`, `as_isc4_port_developer` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<AirportDeveloper>,
    /// The port developer subobject.
    pub base: PortDeveloperImpl,
    pub(crate) budget: PortBudget,
}

impl AirportDeveloper {
    /// Builds a new airport developer on top of its base, with no department budget yet and with the tunables, zone type, history ID, department ID and occupant group set to their defaults.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let base = PortDeveloperImpl::new();
            base.put_tuning_instance(0xca270e9d);
            base.put_zone_type(11);
            base.put_history_id(0x6a3e9032);
            base.put_occupant_group(0x1508);
            AirportDeveloper { me: me.clone(), base, budget: PortBudget::new(AIRPORT_DEPARTMENT_ID) }
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4AirportDeveloper without its Rc") as TargetRef
    }

    fn ms2(&self) -> Rc<dyn framework::message2::MessageServer2Interface> {
        self.base.ms2.borrow().clone().expect("this+0x30 null (the original does not check)")
    }

    /// Initializes the developer once and returns early if already initialized. Runs the base initialization, then creates the airport department budget if it is missing: names it, sets max funding to 1.2, creates line item 1 and hides it from display. Finally subscribes to the six notifications.
    pub fn init(&self) -> bool {
        if self.base.initialized() {
            return true;
        }
        if !self.base.init(self) {
            return false;
        }
        let budget_sim = self.base.budget_sim.borrow().clone().expect("this+0x50 null (the original does not check)");
        if let Some(dept) = budget_sim.get_department_budget(AIRPORT_DEPARTMENT_ID) {
            *self.budget.department.borrow_mut() = Some(dept);
        } else {
            let dept = budget_sim
                .create_department_budget(AIRPORT_DEPARTMENT_ID, PORT_DEPARTMENT_TYPE)
                .expect("CreateDepartmentBudget null (the original AddRefs it)");
            *self.budget.department.borrow_mut() = Some(dept.clone());
            dept.set_department_name(AIRPORT_DEPARTMENT_NAME.0, AIRPORT_DEPARTMENT_NAME.1);
            dept.set_max_allowed_funding_percentage(&Percentage(AIRPORT_MAX_FUNDING));
            let _ = dept.create_line_item(1, false);
            let line = dept.get_line_item(1).expect("GetLineItem(1) null (the original does not check)");
            line.set_display_flag(1, false);
        }
        let ms2 = self.ms2();
        let target = self.target();
        AIRPORT_MESSAGES.add(&*ms2, &target);
        true
    }

    /// Shuts down only after init: unsubscribes the six notifications, runs the base shutdown (its result is returned), and releases the department.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized() {
            return true;
        }
        let ms2 = self.ms2();
        let target = self.target();
        AIRPORT_MESSAGES.remove(&*ms2, &target);
        let r = self.base.shutdown(self);
        self.budget.department.borrow_mut().take();
        r
    }

    /// Handles messages. The six upgrade messages grow the ports and return true. All others go to the base.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        if AIRPORT_MESSAGES.contains(msg.get_type()) {
            self.base.grow_ports_to_next_stage(self);
            return true;
        }
        self.base.do_message(self, msg)
    }

    /// Writes version 2 as a u16, then the base state.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        self.base.write(os)
    }

    /// Reads state. Returns false unless the version is 2; otherwise reads the base. The version starts at 0 here.
    pub fn read(&self, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        self.base.read(is)
    }

    /// Sends advisor upgrade messages based on the lot's size class from its configuration: 1 is small, 2 medium, 3 large. The first event is sent at stage 0 and the second after it. Any other size class maps to 0.
    pub fn send_advisor_upgrade_message(&self, lot: &PortLotRef) {
        let (size, first) = {
            let l = lot.borrow();
            (self.base.config_of(&l).size.trunc::<u8>(), l.stage == 0)
        };
        let (a, b) = match size {
            1 => (MSG_AIRPORT_SMALL_FIRST, MSG_AIRPORT_SMALL_NEXT),
            3 => (MSG_AIRPORT_LARGE_FIRST, MSG_AIRPORT_LARGE_NEXT),
            2 => (MSG_AIRPORT_MEDIUM_FIRST, MSG_AIRPORT_MEDIUM_NEXT),
            _ => (0, 0),
        };
        self.base.send_advisor_message(if first { a } else { b });
    }

    /// Number of airports. Size 0 returns the full list length (low 32 bits). Other sizes return the base count for that size.
    pub fn get_num_airports(&self, size: ePortSize) -> u32 {
        if size.0 == 0 {
            return self.base.lots.borrow().len().trunc::<u32>();
        }
        self.base.get_num_ports_by_size(self, size.0).cast_unsigned()
    }

    /// Returns the trips recorded for the lot.
    pub fn get_trips_for_port(&self, lot: &PortLot) -> u32 {
        lot.trips.cast_unsigned()
    }

    /// Updates the budget of line item 1 to the required amount.
    pub fn update_budget(&self) {
        self.budget.update_budget(&self.base);
    }

    /// Returns the allocated funding.
    pub fn get_allocated_funding(&self) -> i64 {
        self.budget.get_allocated_funding()
    }

    /// Looks up the usage values (trips and capacity) for an airport lot, writing them to the out-parameters.
    pub fn get_airport_usage_values(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        trips: &mut u32,
        capacity: &mut u32,
    ) -> bool {
        self.budget.get_usage_values(self, lot, trips, capacity)
    }

    /// Total trips across all airports: the sum of each port's trips, wrapping on 32-bit overflow.
    pub fn get_num_airport_trips(&self) -> i32 {
        let mut n = 0i32;
        let lots = self.base.lots.borrow().clone();
        for pl in &lots {
            n = n.wrapping_add(self.get_trips_for_port(&pl.borrow()).cast_signed());
        }
        n
    }

    /// Maintenance cost of the given lot.
    pub fn get_maintenance_cost(&self, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        self.budget.get_maintenance_cost(&self.base, lot)
    }

    /// Monthly update, only when lots exist. Fetches the traffic simulator's occupant counts for each subnetwork (two count vectors; the first one's length sets the subnetwork count). Zeroes every port lot's trips and adds each lot to the lot lists of the subnetworks it serves. Reads the funding ratio of line item 1.
    /// For each non-empty subnetwork: capacity = int(float(sum of stage capacities) * ratio); total = `float(count_a` + `count_b`) as u32. Each lot receives int64(float(u32(int64(float(capacity) * ratio))) / float(capacity) * total) added to its trips.
    /// A subnetwork index past the count would corrupt memory; here it panics instead, as does a second count vector shorter than the first.
    pub fn do_monthly_tick(&self) {
        if self.base.lots.borrow().is_empty() {
            return;
        }
        let city = self.base.city.borrow().clone().expect("this+0x48 null (the original does not check)");
        let traffic = city.get_traffic_simulator().expect("GetTrafficSimulator null (the original does not check)");
        let mut count_a: Vec<u32> = Vec::new();
        let mut count_b: Vec<u32> = Vec::new();
        traffic.get_occupant_count_for_all_subnetworks(SUBNET_COUNT_A, &mut count_a);
        traffic.get_occupant_count_for_all_subnetworks(SUBNET_COUNT_B, &mut count_b);
        let n = count_a.len().trunc::<i32>();
        // `new std::list<cPortLot*>[n]`, each a push_back list.
        let mut subnets: Vec<Vec<PortLotRef>> = (0..n.max(0)).map(|_| Vec::new()).collect();
        let mut ids: Vec<u32> = Vec::new();
        let lots = self.base.lots.borrow().clone();
        for pl in &lots {
            pl.borrow_mut().trips = 0;
            let lot = pl.borrow().get_lot();
            traffic.get_subnetworks_for_lot(lot.as_ref(), &mut ids);
            if !ids.is_empty() {
                for &id in &ids {
                    subnets[id as usize].push(pl.clone());
                }
                ids.clear();
            }
        }
        let line = self.budget.dept().get_line_item(1);
        let ratio = funding_ratio(line.as_ref());
        for (i, list) in subnets.iter_mut().enumerate() {
            if list.is_empty() {
                continue;
            }
            let mut sum = 0u32;
            for pl in list.iter() {
                let l = pl.borrow();
                sum = sum.wrapping_add(self.base.config_of(&l).rules[l.stage as usize].trips);
            }
            let total = count_a[i].wrapping_add(count_b[i]);
            let cap = cvtt_i32(sum.cast_signed().to_f32_lossy() * ratio);
            let total_f = total.to_f32_lossy();
            let cap_f = cap.to_f32_lossy();
            for pl in list.iter() {
                let trips = {
                    let l = pl.borrow();
                    self.base.config_of(&l).rules[l.stage as usize].trips
                };
                let scaled = cvtt_i64(trips.to_f32_lossy() * ratio).trunc::<u32>();
                let add = cvtt_i64(scaled.to_f32_lossy() / cap_f * total_f).trunc::<i32>();
                let mut l = pl.borrow_mut();
                l.trips = l.trips.wrapping_add(add);
            }
            list.clear();
        }
    }
}

impl Drop for AirportDeveloper {
    /// Destructor: only the base is dropped.
    fn drop(&mut self) {}
}

impl Object for AirportDeveloper {
    // Returns this object for its own interface identifier. All other interfaces are forwarded to the base port developer.
    framework::interfaces! { AirportDeveloper {
        dyn AirportDeveloperInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn PortDeveloperInterface,
    } }

    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Reference count increment is delegated to the base.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Reference count release is delegated to the base. The last release runs final release, which shuts the developer down.
            framework::refcount::Op::Release => self.base.release(self),
            framework::refcount::Op::Get => self.base.ref_count(),
        }
    }
}

impl PortDeveloperHost for AirportDeveloper {
    fn port_base(&self) -> &PortDeveloperImpl {
        &self.base
    }
    fn as_message_target(&self) -> TargetRef {
        self.target()
    }
    framework::delegate! { to self.base;
        /// Average efficiency, delegated to the base.
        fn get_avg_efficiency(&self) -> f32;
        /// Port count by size and stage, delegated to the base.
        fn get_num_ports(&self, sizes: i32, stages: i32) -> i32;
    }
    framework::delegate! { to self.base, hooks self;
        /// Final release, delegated to the base.
        fn final_release(&self) -> u32;
    }
    fn get_trips_for_port(&self, lot: &PortLot) -> u32 {
        AirportDeveloper::get_trips_for_port(self, lot)
    }
    /// Stage-change hook. Does nothing.
    fn on_stage_change(&self, _lot: &PortLotRef) {}
    /// New-lot hook. Does nothing.
    fn on_new_lot_created(&self, _lot: &PortLotRef) {}
    fn send_advisor_upgrade_message(&self, lot: &PortLotRef) {
        AirportDeveloper::send_advisor_upgrade_message(self, lot);
    }
    fn do_monthly_tick(&self) {
        AirportDeveloper::do_monthly_tick(self);
    }
    fn update_budget(&self) {
        AirportDeveloper::update_budget(self);
    }
    fn get_allocated_funding(&self) -> i64 {
        AirportDeveloper::get_allocated_funding(self)
    }
}

impl AirportDeveloperInterface for AirportDeveloper {
    fn init(&self) -> bool {
        AirportDeveloper::init(self)
    }
    fn shutdown(&self) -> bool {
        AirportDeveloper::shutdown(self)
    }
    fn get_avg_efficiency(&self) -> f32 {
        self.base.get_avg_efficiency()
    }
    /// Simulator type of the airport developer.
    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE_AIRPORT
    }
    framework::delegate! { to self.base;
        /// Least efficient port lookup, delegated to the base.
        fn get_least_efficient_port(&self, out_percentage: &mut Percentage, out_point: &mut GridPoint<i32>) -> bool;
        /// Collects all port lots, delegated to the base.
        fn get_all_port_lots(&self, out_lots: &mut Vec<Rc<dyn LotInterface>>);
        fn get_num_ports(&self, size: i32, bit_limit: i32) -> i32;
    }
    /// Returns the base viewed as the port developer interface.
    fn as_port_developer(&self) -> Option<Rc<dyn PortDeveloperInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn PortDeveloperInterface>)
    }
    fn get_num_airports(&self, port_size: ePortSize) -> u32 {
        AirportDeveloper::get_num_airports(self, port_size)
    }
    fn get_airport_usage_values(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        out_used: &mut u32,
        out_capacity: &mut u32,
    ) -> bool {
        AirportDeveloper::get_airport_usage_values(self, lot, out_used, out_capacity)
    }
    fn get_num_airport_trips(&self) -> i32 {
        AirportDeveloper::get_num_airport_trips(self)
    }
    fn get_maintenance_cost(&self, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        AirportDeveloper::get_maintenance_cost(self, lot)
    }
}

/// The `base` subobject: the same thunks (the `PortDeveloperInterface` trait also carries further
/// methods, which are this class's).
impl PortDeveloperInterface for AirportDeveloper {
    fn init(&self) -> bool {
        AirportDeveloper::init(self)
    }
    fn shutdown(&self) -> bool {
        AirportDeveloper::shutdown(self)
    }
    fn get_avg_efficiency(&self) -> f32 {
        self.base.get_avg_efficiency()
    }
    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE_AIRPORT
    }
    framework::delegate! { to self.base;
        fn get_least_efficient_port(&self, out_percentage: &mut Percentage, out_point: &mut GridPoint<i32>) -> bool;
        fn get_all_port_lots(&self, out_lots: &mut Vec<Rc<dyn LotInterface>>);
        fn get_num_ports(&self, size: i32, bit_limit: i32) -> i32;
    }
    fn as_port_developer(&self) -> Option<Rc<dyn PortDeveloperInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn PortDeveloperInterface>)
    }
    fn get_num_airports(&self, port_size: ePortSize) -> i32 {
        AirportDeveloper::get_num_airports(self, port_size).cast_signed()
    }
    fn get_airport_usage_values(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        out_used: &mut u32,
        out_capacity: &mut u32,
    ) -> bool {
        AirportDeveloper::get_airport_usage_values(self, lot, out_used, out_capacity)
    }
    fn get_num_airport_trips(&self) -> i32 {
        AirportDeveloper::get_num_airport_trips(self)
    }
    fn get_maintenance_cost(&self, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        AirportDeveloper::get_maintenance_cost(self, lot)
    }
}

impl Serializable for AirportDeveloper {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AirportDeveloper::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AirportDeveloper::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class ID that identifies the airport developer.
        return CLSID_AIRPORT_DEVELOPER
    }
}

impl MessageTarget2Interface for AirportDeveloper {
    fn do_message(&self, msg: &MessageRef) -> bool {
        AirportDeveloper::do_message(self, msg)
    }
}

#[cfg(test)]
mod tests_budget;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
pub(crate) mod tests_support;
#[cfg(test)]
mod tests_tick;
