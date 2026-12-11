//! Port of the original game ordinance simulator (card R5-O0-06).
//! Fields: the month's expense and income, the pending income (enactment and retracement amounts accumulated until the next month), and a map of ordinances keyed by id. The map lives in a `RefCell`. The struct also tracks an initialized flag and a flag that records whether the state was read from a save.
//! Differences from the original:
//! - Standard ordinances are created with `ctx().create::<dyn Ordinance>` in place of the original instance-creation call. The key is then set with `SetKey`, which is not part of `Ordinance`, so it is called on the concrete simple type.
//! - Loops over the map iterate over a copy of the values, because the map sits in a `RefCell` and the virtual calls re-enter the simulator. The map is never modified inside those loops.
//! - When a global (the simulator or the city) is null, the call is skipped rather than dereferenced. A null object read by `Read` is also skipped.

use crate::tract_developer::mods_want;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use avenue_mod_api::{Hook, OrdinanceAvailableEvent, OrdinanceChangedEvent, OrdinanceMonthlyEvent};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Interface ID under which query-interface returns the simulator's message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Class ID of the simulator.
pub const CLSID_ORDINANCE_SIMULATOR: u32 = 0xa990c08e;
/// Monthly tick message. `do_message` runs the monthly simulation when it arrives.
pub const MSG_SIM_MONTHLY: u32 = <msg::GraphsView as MessageId>::ID;
/// Start-of-simulation message. `do_message` runs `simulation_begin` when it arrives.
pub const MSG_SIM_BEGIN: u32 = <msg::IntervalBase as MessageId>::ID;
/// Message ID for the monthly ordinance simulation step.
pub const MSG_ORDINANCE_MONTHLY: u32 = <msg::OrdinanceMonthly as MessageId>::ID;
/// Message ID announcing that an ordinance's availability changed.
pub const MSG_ORDINANCE_AVAILABLE: u32 = <msg::OrdinanceAvailable as MessageId>::ID;
/// Message ID announcing that an ordinance was turned on or off.
pub const MSG_ORDINANCE_ON: u32 = <msg::OrdinanceOn as MessageId>::ID;
/// Resource type of the ordinance exemplars loaded at startup.
pub const TYPE_EXEMPLAR: u32 = 0x6534284a;
/// Exemplar property that holds the exemplar type. A value of 14 marks a standard ordinance.
pub const PROP_EXEMPLAR_TYPE: u32 = 0x10;
pub const EXEMPLAR_TYPE_ORDINANCE: u32 = 14;
/// Variant type tag for `u32` values, read when computing the cumulative offset and factor.
const VAR_UINT32: u32 = 6;
const VAR_SINT32: u32 = 7;
const VAR_FLOAT32: u32 = 10;
const VAR_UINT32_ARRAY: u32 = 0x8006;
const VAR_SINT32_ARRAY: u32 = 0x8007;
const VAR_FLOAT32_ARRAY: u32 = 0x800a;

thread_local! {
    /// Static-initialization flag: records whether the process-wide setup has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Returns the static-initialization flag, for tests.
pub fn static_initialized() -> bool {
    STATIC_INITIALIZED.with(std::cell::Cell::get)
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

use av_iface::get_property_value as get_property_u32;
use framework::cast::*;

fn add_income(income: &Cell<i64>, expense: &Cell<i64>, v: i64) {
    if v > 0 {
        income.set(income.get().wrapping_add(v));
    } else {
        expense.set(expense.get().wrapping_add(v.wrapping_neg()));
    }
}

/// OrdinanceSimulator (sizeof 0x50).
pub struct OrdinanceSimulator {
    /// Self handle: `as_target`, `me_face` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Whether Init has run.
    pub initialized: Cell<bool>,
    /// Whether Read loaded the state from the save (Init does not reload the defaults).
    pub loaded_from_save: Cell<bool>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The monthly expense of the ordinances.
    pub ordinance_monthly_expense: Cell<i64>,
    /// The monthly income of the ordinances.
    pub ordinance_monthly_income: Cell<i64>,
    /// Income from enactment and retracment, held until the next month.
    pub pending_income: Cell<i64>,
    /// A map from unsigned integer keys to reference-counted ordinance handles.
    pub ordinances: RefCell<BTreeMap<u32, Rc<dyn Ordinance>>>,
}

impl OrdinanceSimulator {
    /// O construtor (inline na fábrica): tudo zero, o mapa vazio.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            loaded_from_save: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            ordinance_monthly_expense: Cell::new(0),
            ordinance_monthly_income: Cell::new(0),
            pending_income: Cell::new(0),
            ordinances: RefCell::new(BTreeMap::new()),
        })
    }

    /// The address that the original passes as `this` (SetVoid1): stable while the Rc lives.
    pub fn this_ptr(&self) -> u64 {
        std::ptr::from_ref::<Self>(self) as u64
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn snapshot(&self) -> Vec<Rc<dyn Ordinance>> {
        self.ordinances.borrow().values().cloned().collect()
    }

    /// `new StandardMessage; SetType; SetVoid1(this); SetUnknown(this)`, data2/data3 when
    /// given, and `SL::spMS2`'s MessagePost(msg, 0) (`DoMonthlySimulation` `OrdinanceMonthly`,
    /// `SetOrdinanceAvailable` `OrdinanceAvailable`, `SetOrdinanceOn` `OrdinanceOn`).
    fn post<M: MessageId<Data = M>>(&self, m: &M) {
        if let Some(ms2) = sl_ms2() {
            ms2.post(m, false);
        }
    }

    /// The simulator's own face for the `Object` slot of its messages.
    fn me_face(&self) -> Option<Rc<dyn OrdinanceSimulatorInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn OrdinanceSimulatorInterface>)
    }

    /// Clears the static-initialization flag. Always returns true.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        STATIC_INITIALIZED.with(|c| c.set(false));
        true
    }

    /// Loads all standard ordinances. Does nothing without a resource manager. Otherwise it lists the available ordinance exemplars and enumerates their keys, adding each one with `add_ordinance_data_static`.
    pub fn load_all_standard_ordinances(&self) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(keys) = rm.get_available_resource_list_for_type(TYPE_EXEMPLAR) else { return };
        for key in &keys {
            Self::add_ordinance_data_static(key, self);
        }
    }

    /// Fetches the exemplar for the key. If its `ExemplarType` is 14, creates a standard ordinance from it. The exemplar is released by dropping its `Rc`.
    pub fn add_ordinance_data_static(key: &PersistResourceKey, simulator: &OrdinanceSimulator) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(exemplar) =
            rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())
        else {
            return;
        };
        let holder = exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let mut t = 0u32;
        if get_property_u32(&*holder, PROP_EXEMPLAR_TYPE, &mut t) && t == EXEMPLAR_TYPE_ORDINANCE {
            simulator.create_standard_ordinance(key);
        }
    }

    /// Creates a standard ordinance for the key, sets its key, and initializes it. It is inserted under its id only if that id is not already in the map.
    pub fn create_standard_ordinance(&self, key: &PersistResourceKey) {
        let Some(ord) = ctx().create::<dyn Ordinance>(key.instance_id) else { return };
        ord.set_key(key);
        ord.init();
        let id = ord.get_id();
        self.ordinances.borrow_mut().entry(id).or_insert(ord);
    }

    /// The part shared by `DoMonthlySimulation` and `SimulationBegin`: it calls `is_available` and
    /// `check_conditions`, and if they differ, it sets the ordinance's availability using its id.
    fn update_availability(&self, ord: &dyn Ordinance) {
        let avail = ord.is_available();
        let cond = conditions_met(ord);
        if !avail {
            if cond {
                self.set_ordinance_available(ord.get_id(), true);
            }
        } else if !cond {
            self.set_ordinance_available(ord.get_id(), false);
        }
    }

    /// Monthly step. The pending amount becomes income if it is positive, otherwise expense. The monthly adjusted income of each ordinance that is on and simulates is added to the month's income. Availability is then refreshed, and the monthly message is sent.
    pub fn do_monthly_simulation(&self) {
        let (inc, exp) = (&self.ordinance_monthly_income, &self.ordinance_monthly_expense);
        inc.set(0);
        exp.set(0);
        let pending = self.pending_income.get();
        if pending > 0 {
            inc.set(pending);
        } else {
            exp.set(pending.wrapping_neg());
        }
        self.pending_income.set(0);
        for ord in self.snapshot() {
            if ord.is_on() && ord.simulate() {
                add_income(inc, exp, monthly_income(&*ord));
            }
            self.update_availability(&*ord);
        }
        self.post(&msg::OrdinanceMonthly { simulator_ptr: self.this_ptr(), simulator: self.me_face() });
    }

    /// Start of the simulation. Resets expense and income to zero, leaving the pending amount untouched. Refreshes availability and sums the monthly adjusted income of the ordinances that are on.
    pub fn simulation_begin(&self) {
        let (inc, exp) = (&self.ordinance_monthly_income, &self.ordinance_monthly_expense);
        exp.set(0);
        inc.set(0);
        for ord in self.snapshot() {
            self.update_availability(&*ord);
            if ord.is_on() {
                add_income(inc, exp, monthly_income(&*ord));
            }
        }
    }
}

impl Drop for OrdinanceSimulator {
    /// Drops the ordinance map, releasing each ordinance.
    fn drop(&mut self) {
        self.ordinances.get_mut().clear();
    }
}

impl Object for OrdinanceSimulator {
    // Query-interface is matched in order. `AddRef` increments the reference count. `Release` decrements it while the count stays at least one and returns the new count. Otherwise it runs shutdown and drops the object, returning 0.
    framework::interfaces! { OrdinanceSimulator [ref_count => OrdinanceSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn OrdinanceSimulatorInterface,
    } }
}

impl MessageTarget2Interface for OrdinanceSimulator {
    /// Handles the monthly message by running the monthly simulation, and the start-of-simulation message by running `simulation_begin`. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        if t == MSG_SIM_MONTHLY {
            self.do_monthly_simulation();
        } else if t == MSG_SIM_BEGIN {
            self.simulation_begin();
        }
        true
    }
}

impl Serializable for OrdinanceSimulator {
    /// Writes version 4 as a `u16`, then expense, income, the map size as a `u32`, each ordinance via serialization, and finally the pending amount. Returns true if the stream reports no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        s.set_sint64(self.ordinance_monthly_expense.get());
        s.set_sint64(self.ordinance_monthly_income.get());
        s.set_uint32(self.ordinances.borrow().len().trunc::<u32>());
        for ord in self.snapshot() {
            ::av_lib::load_save::write_serializable_rc(s, Some(&ord));
        }
        s.set_sint64(self.pending_income.get());
        !s.get_error()
    }
    /// Returns false unless the version is 4. Reads expense, income and the count, then clears the map and reads each serialized object. Objects that support the ordinance interface are inserted keyed by their ordinance id, or by their class ID when the id is zero. Then reads the pending amount and sets the read-from-save flag. Returns true if the stream reports no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 4 {
            return false;
        }
        let mut expense = self.ordinance_monthly_expense.get();
        let mut income = self.ordinance_monthly_income.get();
        let mut count = 0u32;
        s.get_sint64(&mut expense);
        s.get_sint64(&mut income);
        self.ordinance_monthly_expense.set(expense);
        self.ordinance_monthly_income.set(income);
        s.get_uint32(&mut count);
        self.ordinances.borrow_mut().clear();
        for _ in 0..count {
            // A corrupt count (e.g. 0xFFFFFFFF) ends at the first stream error instead of spinning.
            if s.get_error() {
                return false;
            }
            let Ok(Some(ser)) = ::av_lib::load_save::read_serializable::<dyn Serializable>(s, false) else {
                continue;
            };
            if let Some(ord) = framework::object::role::<dyn Ordinance, _>(&ser) {
                // Keyed by ordinance id, as when added: custom ordinances share one class. An
                // ordinance without an id keeps its class id.
                let key = match ord.get_id() {
                    0 => ser.get_gzclsid(),
                    id => id,
                };
                self.ordinances.borrow_mut().insert(key, ord);
            }
        }
        let mut pending = self.pending_income.get();
        s.get_sint64(&mut pending);
        self.pending_income.set(pending);
        self.loaded_from_save.set(true);
        !s.get_error()
    }
    framework::gzclsid! {
        /// Returns the simulator's class ID.
        return CLSID_ORDINANCE_SIMULATOR
    }
}

impl OrdinanceSimulatorInterface for OrdinanceSimulator {
    /// Runs once. On first run, registers the static shutdown with the application object. Registers this simulator as an agent of the simulator service with parameters 8, 6 and 2 and its name. Unless a save is being read, zeroes the expense, income, pending and map fields and loads the defaults. Clears the read-from-save flag.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            STATIC_INITIALIZED.with(|c| c.set(true));
            if let Some(app) = ctx().try_sc4() {
                app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
            }
        }
        if let Some(sim) = ctx().try_simulator() {
            let name = EngineString::from_str("cSC4OrdinanceSimulator");
            sim.add_agent(self.as_target().as_ref(), 6, &name, 2);
        }
        if !self.loaded_from_save.get() {
            self.ordinance_monthly_expense.set(0);
            self.ordinance_monthly_income.set(0);
            self.pending_income.set(0);
            self.load_all_standard_ordinances();
        }
        self.loaded_from_save.set(false);
        true
    }

    /// Runs once. Unregisters this simulator as an agent from the city's simulator.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        if let Some(sim) = ctx().try_city().and_then(|c| c.get_simulator()) {
            sim.remove_agent_by_target(self.as_target().as_ref());
        }
        true
    }

    /// Adds an ordinance, first removing any existing entry with the same id, and inserts it keyed by its id. If it is available, clears its own availability flag and marks the id available here. If it is on, clears its own on flag and marks the id on here. If it is still unavailable but its conditions pass, marks the id available. Returns true.
    fn add_ordinance(&self, ordinance: Option<&Rc<dyn Ordinance>>) -> bool {
        let Some(ord) = ordinance else { return false };
        self.remove_ordinance(Some(ord));
        let id = ord.get_id();
        self.ordinances.borrow_mut().entry(id).or_insert_with(|| ord.clone());
        if ord.is_available() {
            ord.set_available(false);
            self.set_ordinance_available(ord.get_id(), true);
        }
        if ord.is_on() {
            ord.set_on(false);
            self.set_ordinance_on(ord.get_id(), true);
        }
        if ord.is_available() {
            return true;
        }
        if conditions_met(&**ord) {
            self.set_ordinance_available(ord.get_id(), true);
        }
        true
    }

    /// Removes the ordinance with the same id. If the stored one is on, turns it off. If it is available, marks it unavailable. Then erases it.
    fn remove_ordinance(&self, ordinance: Option<&Rc<dyn Ordinance>>) -> bool {
        let Some(ord) = ordinance else { return false };
        let id = ord.get_id();
        let Some(found) = self.ordinances.borrow().get(&id).cloned() else { return false };
        if found.is_on() {
            self.set_ordinance_on(found.get_id(), false);
        }
        if found.is_available() {
            self.set_ordinance_available(found.get_id(), false);
        }
        self.ordinances.borrow_mut().remove(&id);
        true
    }

    /// Returns whether the given ordinance id is available.
    fn is_ordinance_available(&self, ordinance_id: u32) -> bool {
        self.get_ordinance_by_id(ordinance_id).is_some_and(|o| o.is_available())
    }

    /// Returns whether the given ordinance id is on.
    fn is_ordinance_on(&self, ordinance_id: u32) -> bool {
        self.get_ordinance_by_id(ordinance_id).is_some_and(|o| o.is_on())
    }

    /// Returns whether the given ordinance id is available but not turned on.
    fn is_ordinance_available_but_off(&self, ordinance_id: u32) -> bool {
        let Some(o) = self.get_ordinance_by_id(ordinance_id) else { return false };
        if !o.is_available() {
            return false;
        }
        !o.is_on()
    }

    /// Sets an ordinance's availability. Turning availability off for an ordinance that is on first switches it off. Updates the ordinance's availability and sends the availability-change message with its id and new availability. Turning availability on for an ordinance that is already on clears its own on flag and re-applies on through the simulator.
    fn set_ordinance_available(&self, ordinance_id: u32, available: bool) -> bool {
        let Some(ord) = self.get_ordinance_by_id(ordinance_id) else { return false };
        if ord.is_available() == available {
            return true;
        }
        if !available && ord.is_on() {
            self.set_ordinance_on(ordinance_id, false);
        }
        ord.set_available(available);
        let id = ord.get_id();
        let avail = ord.is_available();
        self.post(&msg::OrdinanceAvailable {
            simulator_ptr: self.this_ptr(),
            simulator: self.me_face(),
            ordinance_id: id,
            available: avail,
        });
        if available && ord.is_on() {
            ord.set_on(false);
            self.set_ordinance_on(ordinance_id, true);
        }
        true
    }

    /// Returns the number of available ordinances.
    fn get_ordinance_available_count(&self) -> i32 {
        self.snapshot().iter().fold(0i32, |n, o| n.wrapping_add(i32::from(o.is_available())))
    }

    /// Writes the ids of available ordinances into the given array, and the count into the second parameter.
    fn get_ordinance_available_array(&self, ids: &mut [u32], out_count: &mut u32) -> i32 {
        let (mut n, mut total) = (0u32, 0i32);
        let cap = (*out_count as usize).min(ids.len()) as u32;
        for o in self.snapshot() {
            if o.is_available() {
                total = total.wrapping_add(1);
                if n < cap {
                    ids[n as usize] = o.get_id();
                    n += 1;
                }
            }
        }
        *out_count = n;
        total
    }

    /// Changes an ordinance's on state. Turning it on adds its enactment income to the pending amount. Turning it off adds its retracement income. Then sends the on-change message with its id and new state.
    fn set_ordinance_on(&self, ordinance_id: u32, is_on: bool) -> bool {
        let Some(ord) = self.get_ordinance_by_id(ordinance_id) else { return false };
        if ord.is_on() == is_on {
            return true;
        }
        ord.set_on(is_on);
        let v = if is_on { ord.get_enactment_income() } else { ord.get_retracment_income() };
        self.pending_income.set(self.pending_income.get().wrapping_add(v));
        let id = ord.get_id();
        let on = ord.is_on();
        self.post(&msg::OrdinanceOn {
            simulator_ptr: self.this_ptr(),
            simulator: self.me_face(),
            ordinance_id: id,
            on,
        });
        notify_changed(id, on);
        true
    }

    /// Returns the number of ordinances that are on.
    fn get_ordinance_on_count(&self) -> i32 {
        self.snapshot().iter().fold(0i32, |n, o| n.wrapping_add(i32::from(o.is_on())))
    }

    /// Writes the ids of ordinances that are on into the given array, and the count into the second parameter.
    fn get_ordinance_on_array(&self, ids: &mut [u32], out_count: &mut u32) -> i32 {
        let (mut n, mut total) = (0u32, 0i32);
        let cap = (*out_count as usize).min(ids.len()) as u32;
        for o in self.snapshot() {
            if o.is_on() {
                total = total.wrapping_add(1);
                if n < cap {
                    ids[n as usize] = o.get_id();
                    n += 1;
                }
            }
        }
        *out_count = n;
        total
    }

    /// Returns whether the given ordinance id is enabled.
    fn is_ordinance_enabled(&self, ordinance_id: u32) -> bool {
        self.get_ordinance_by_id(ordinance_id).is_some_and(|o| o.is_enabled())
    }

    fn set_ordinance_enabled(&self, ordinance_id: u32, enabled: bool) -> bool {
        let Some(o) = self.get_ordinance_by_id(ordinance_id) else { return false };
        o.set_enabled(enabled);
        true
    }

    /// The return value is the total number of ordinances in the map.
    fn get_ordinance_id_array(&self, ids: &mut [u32], out_count: &mut u32) -> i32 {
        let (mut n, mut total) = (0u32, 0i32);
        let cap = (*out_count as usize).min(ids.len()) as u32;
        for o in self.snapshot() {
            if n < cap {
                ids[n as usize] = o.get_id();
                n += 1;
            }
            total = total.wrapping_add(1);
        }
        *out_count = n;
        total
    }

    /// Looks up the ordinance by name and returns its ID, or 0 when no ordinance matches.
    fn get_ordinance_id_by_name(&self, name: &EngineString) -> u32 {
        self.get_ordinance_by_name(name).map_or(0, |o| o.get_id())
    }

    /// Does not add a reference count to the returned ordinance.
    fn get_ordinance_by_id(&self, ordinance_id: u32) -> Option<Rc<dyn Ordinance>> {
        self.ordinances.borrow().get(&ordinance_id).cloned()
    }

    /// Returns the first ordinance, in ID order, whose name matches the given name case-insensitively (both sides lowercased).
    fn get_ordinance_by_name(&self, name: &EngineString) -> Option<Rc<dyn Ordinance>> {
        let mut want = EngineString::from_str(name.to_char());
        want.make_lower();
        for o in self.snapshot() {
            let mut n = EngineString::from_str(o.get_name().to_char());
            n.make_lower();
            if n.to_char().as_bytes() == want.to_char().as_bytes() {
                return Some(o);
            }
        }
        None
    }

    fn get_ordinance_monthly_expense(&self) -> i64 {
        self.ordinance_monthly_expense.get()
    }

    fn get_ordinance_monthly_income(&self) -> i64 {
        self.ordinance_monthly_income.get()
    }

    /// Sums property `a0` across the enabled ordinances' miscellaneous properties. Scalar Uint32/Sint32 values are read as signed 32-bit. Array properties (Sint32 or Uint32) contribute the element at index `a1` when the array length exceeds `a1`. If nothing applies the result is 0.
    fn get_cumulative_offset(&self, property_id: u32, index: u32) -> i32 {
        let mut total = 0i32;
        for o in self.snapshot() {
            if !o.is_on() {
                continue;
            }
            let Some(h) = o.get_misc_properties() else { continue };
            if !h.has_property(property_id) {
                continue;
            }
            // The original does not test the `get_property` result for null.
            let p = h.get_property(property_id).expect("GetProperty depois de HasProperty");
            let v = p.get_property_value_mut();
            let x = match v.get_type() {
                VAR_UINT32 | VAR_SINT32 => v.as_sint32_2(),
                VAR_SINT32_ARRAY if v.get_count() > index => {
                    v.sint32_values().get(index as usize).copied().unwrap_or_default()
                }
                VAR_UINT32_ARRAY if v.get_count() > index => {
                    v.uint32_values().get(index as usize).copied().unwrap_or_default().cast_signed()
                }
                _ => 0,
            };
            total = total.wrapping_add(x);
        }
        total
    }

    /// Multiplies together, in f32, property `a0` from the enabled ordinances. Each contributes its Float32 value or, for Float32 array properties, the element at index `a1` when the array length exceeds `a1`. If nothing applies the result is 1.0.
    fn get_cumulative_factor(&self, property_id: u32, array_index: u32) -> f32 {
        let mut acc = 1.0f32;
        for o in self.snapshot() {
            if !o.is_on() {
                continue;
            }
            let Some(h) = o.get_misc_properties() else { continue };
            if !h.has_property(property_id) {
                continue;
            }
            let p = h.get_property(property_id).expect("GetProperty depois de HasProperty");
            let v = p.get_property_value();
            let x = match v.get_type() {
                VAR_FLOAT32_ARRAY if v.get_count() > array_index => {
                    v.float32_values().get(array_index as usize).copied().unwrap_or_default()
                }
                VAR_FLOAT32 => v.as_float32_2(),
                _ => 1.0,
            };
            acc *= x;
        }
        acc
    }
}

/// The ordinance's money for one month (positive: income): a mod's figure when one answers `OrdinanceMonthly`, else
/// the ordinance's own.
fn monthly_income(ord: &dyn Ordinance) -> i64 {
    let own = ord.get_monthly_adjusted_income();
    if !mods_want(Hook::OrdinanceMonthly) {
        return own;
    }
    let id = ord.get_id();
    av_mods::site::with_session(|mods, world, out| {
        mods.ordinance_monthly(world, &OrdinanceMonthlyEvent { id, date: world.date() }, out)
    })
    .flatten()
    .map_or(own, |money| money.0)
}

/// Whether the ordinance may be offered: a mod's answer to `OrdinanceAvailable`, else the ordinance's conditions
/// (which are checked either way).
fn conditions_met(ord: &dyn Ordinance) -> bool {
    let own = ord.check_conditions();
    if !mods_want(Hook::OrdinanceAvailable) {
        return own;
    }
    let event = OrdinanceAvailableEvent { id: ord.get_id() };
    av_mods::site::with_session(|mods, world, out| mods.ordinance_available(world, &event, out))
        .flatten()
        .unwrap_or(own)
}

/// `OrdinanceChanged`, after an ordinance was switched on or off.
fn notify_changed(id: u32, on: bool) {
    if mods_want(Hook::OrdinanceChanged) {
        let mut event = OrdinanceChangedEvent { id, on };
        av_mods::site::with_session(|mods, world, out| mods.ordinance_changed(world, &mut event, out));
    }
}

#[cfg(test)]
mod tests_availability;
#[cfg(test)]
mod tests_ops;

#[cfg(test)]
mod tests_array_capacity {
    use super::*;
    use av_testkit::World;

    /// A caller-supplied count larger than the slice must not index past the slice.
    #[test]
    fn id_arrays_clamp_count_to_slice_length() {
        let _w = World::builder().no_resources().build();
        let sim = OrdinanceSimulator::new();
        for id in 1..=4u32 {
            sim.ordinances.borrow_mut().insert(id, crate::ordinance_simple::OrdinanceSimple::new());
        }
        let mut ids = [0u32; 2];
        let mut count = 100u32;
        sim.get_ordinance_id_array(&mut ids, &mut count);
        assert_eq!(count, 2);
        let mut count = 100u32;
        sim.get_ordinance_on_array(&mut ids, &mut count);
        assert_eq!(count, 0);
        let mut count = 100u32;
        sim.get_ordinance_available_array(&mut ids, &mut count);
        assert!(count <= 2);
    }
}

#[cfg(test)]
mod tests_custom_ordinance_reload {
    use super::*;
    use crate::ordinance_simple::{CLSID_ORDINANCE_SIMPLE, OrdinanceSimple};
    use av_testkit::{RamSegment, World};

    fn factory() -> Rc<dyn Serializable> {
        OrdinanceSimple::new()
    }

    /// A custom ordinance written by the generic ordinance class. Its id is not the class id.
    fn custom(id: u32) -> Rc<dyn Ordinance> {
        let seg = RamSegment::new();
        let blank = OrdinanceSimple::new();
        assert!(seg.write(&*blank, 1, 2, 3));
        let mut record = seg.record(1, 2, 3).expect("record");
        // The id follows the 16-bit version and the initialized byte.
        record[3..7].copy_from_slice(&id.to_le_bytes());
        seg.set_record(1, 2, 3, record);
        let ordinance = OrdinanceSimple::new();
        assert!(seg.read(&*ordinance, 1, 2, 3));
        assert_eq!(ordinance.get_id(), id);
        ordinance
    }

    /// Custom ordinances sharing one class survive a save and reload, are found by their own id
    /// and can be switched on and off afterwards.
    #[test]
    fn custom_ordinances_can_be_toggled_after_reload() {
        const FIRST: u32 = 0x1234_0001;
        const SECOND: u32 = 0x1234_0002;
        let _w = World::builder().no_resources().build();
        let saved = OrdinanceSimulator::new();
        for id in [FIRST, SECOND] {
            saved.ordinances.borrow_mut().insert(id, custom(id));
        }
        let seg = RamSegment::new();
        seg.register_class(CLSID_ORDINANCE_SIMPLE, factory);
        assert!(seg.write(&*saved, 1, 2, 3));
        let loaded = OrdinanceSimulator::new();
        assert!(seg.read(&*loaded, 1, 2, 3));
        assert_eq!(loaded.ordinances.borrow().len(), 2);
        for id in [FIRST, SECOND] {
            assert!(loaded.set_ordinance_available(id, true), "ordinance {id:#x} is found");
            assert!(loaded.set_ordinance_on(id, true));
            assert!(loaded.is_ordinance_on(id));
            assert!(loaded.set_ordinance_on(id, false));
            assert!(!loaded.is_ordinance_on(id));
        }
    }
}

#[cfg(test)]
mod tests_mod_hooks {
    use std::sync::Mutex;

    use av_testkit::api::FakeOrdinance;
    use avenue_mod_api::{Hooks, Money, Registrar, SimHost, SimView};

    use super::*;
    use crate::tract_developer::mod_test_support::with_mod;

    static CHANGES: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());

    /// An ordinance worth 100 a month whose conditions fail.
    #[derive(Default)]
    struct Ord {
        available: Cell<bool>,
        on: Cell<bool>,
    }
    impl Object for Ord {}
    impl FakeOrdinance for Ord {
        fn get_id(&self) -> u32 {
            5
        }
        fn is_available(&self) -> bool {
            self.available.get()
        }
        fn is_on(&self) -> bool {
            self.on.get()
        }
        fn set_available(&self, available: bool) -> bool {
            self.available.set(available);
            true
        }
        fn set_on(&self, on: bool) -> bool {
            self.on.set(on);
            true
        }
        fn check_conditions(&self) -> bool {
            false
        }
        fn simulate(&self) -> bool {
            true
        }
        fn get_monthly_adjusted_income(&self) -> i64 {
            100
        }
        fn get_enactment_income(&self) -> i64 {
            0
        }
        fn get_retracment_income(&self) -> i64 {
            0
        }
    }

    struct Treasurer;
    impl Hooks for Treasurer {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::OrdinanceMonthly);
            r.subscribe(Hook::OrdinanceAvailable);
            r.subscribe(Hook::OrdinanceChanged);
        }
        fn ordinance_monthly(&self, _view: &dyn SimView, e: &OrdinanceMonthlyEvent) -> Option<Money> {
            (e.id == 5).then_some(Money(-30))
        }
        fn ordinance_available(&self, _view: &dyn SimView, e: &OrdinanceAvailableEvent) -> Option<bool> {
            (e.id == 5).then_some(true)
        }
        fn ordinance_changed(&self, _host: &mut dyn SimHost, e: &mut OrdinanceChangedEvent) {
            CHANGES.lock().unwrap().push((e.id, e.on));
        }
    }

    /// Adds the ordinance, switches it on and runs a month: (available, income, expense).
    fn month() -> (bool, i64, i64) {
        let simulator = OrdinanceSimulator::new();
        let ord = Rc::new(Ord::default());
        let face: Rc<dyn Ordinance> = ord.clone();
        simulator.add_ordinance(Some(&face));
        let offered = ord.available.get();
        simulator.set_ordinance_on(5, true);
        simulator.do_monthly_simulation();
        (offered, simulator.get_ordinance_monthly_income(), simulator.get_ordinance_monthly_expense())
    }

    #[test]
    fn a_mod_gates_prices_and_hears_ordinances() {
        // Without a mod: the failing conditions keep it off the list, and the month takes the ordinance's own figure.
        assert_eq!(month(), (false, 100, 0));
        assert!(CHANGES.lock().unwrap().is_empty());
        with_mod(
            || Box::new(Treasurer),
            "sim-read\", \"sim-write",
            || {
                let simulator = OrdinanceSimulator::new();
                let ord = Rc::new(Ord::default());
                let face: Rc<dyn Ordinance> = ord.clone();
                simulator.add_ordinance(Some(&face));
                assert!(ord.available.get(), "the mod offers it");
                simulator.set_ordinance_on(5, true);
                simulator.do_monthly_simulation();
                assert_eq!(simulator.get_ordinance_monthly_expense(), 30);
                assert_eq!(simulator.get_ordinance_monthly_income(), 0);
                assert!(ord.available.get());
                simulator.set_ordinance_on(5, false);
            },
        );
        assert_eq!(*CHANGES.lock().unwrap(), [(5, true), (5, false)]);
    }
}
