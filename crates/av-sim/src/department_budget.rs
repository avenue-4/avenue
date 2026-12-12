//! Department budget and its line items.
//! Model: the objects are `Rc` with state in `Cell`/`RefCell` (decision 2 of av_iface). Cloning an `Rc` takes a reference and dropping it releases one. The line-item map is a `BTreeMap<u32, Rc<LineItem>>` (same ordering as `std::less`), and the set of (object, u32) pairs is a `BTreeSet` ordered by object address. A line item holds its department with a strong `Rc`, so a cycle exists; Shutdown breaks it.
//! The loops over the map and the set walk a copy of the elements, so a callback (the budget simulator or a line item) can re-enter the department without a `RefCell` conflict. Nothing changes the live tree during those loops.
//! Float-to-int conversions match the hardware: NaN and out-of-range inputs give the 'integer indefinite' value rather than saturating as `as` does. Each computation keeps its operation order and f32/f64 width.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::libcxx::ByAddress;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, StandardMessage};
use framework::object::InterfaceId;

/// CLSID of the department budget class. Its query-interface also accepts this ID as the IID of the concrete class, and reading a department from a line item asks for it.
pub const CLSID_DEPARTMENT_BUDGET: u32 = 0xe990bffc;

// The department's query-interface answers its own class ID with the concrete object; the class ID is the concrete type's IID for `com_class!`.
impl InterfaceId for DepartmentBudget {
    const IID: u32 = CLSID_DEPARTMENT_BUDGET;
}
framework::role_slot!(DepartmentBudget);

/// CLSID of the line item class: the same value as the IID of the line item interface.
pub const CLSID_LINE_ITEM: u32 = 0xaa313c9f;
/// Message type that triggers the budget simulator's `FundingPercentageChanged` notification in `send_budget_change_message`; `set_funding_percentage_ex` sends it.
pub const MSG_FUNDING_PERCENTAGE_CHANGED: u32 = <msg::FundingPercentageChanged as MessageId>::ID;
/// Message type that triggers the budget simulator's `NeededFundingChanged` notification in `send_budget_change_message`; the line item's setters and add-to methods send it.
pub const MSG_NEEDED_FUNDING_CHANGED: u32 = <msg::NeededFundingChanged as MessageId>::ID;
/// Message carrying the occupant interface of the object whose local funding changed.
pub const MSG_LOCAL_FUNDING_CHANGED: u32 = <msg::LocalFundingChanged as MessageId>::ID;
/// The 100% percentage, stored as 1.0 (f32).
const PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);

// Conversions with the semantics of the x86 instructions (Rust's `as` saturates and turns NaN into 0).

use framework::x86::cvttss2si;

use framework::x86::cvttss2si64;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttsd2si64;

/// `(int)floorf(v)`: `roundss $9` e `cvttss2si` de 32 bits.
fn floor_to_i32(v: f32) -> i32 {
    cvttss2si(v.floor())
}

/// `SL::spBudgetSim`. The original calls through the pointer without testing: if null, it crashes.
fn budget_sim() -> Rc<dyn BudgetSimulatorInterface> {
    ctx().budget_sim()
}

/// The simulator's date as a mod sees it (1-based month, as the monthly budget sends it); the default date with no
/// simulator.
fn sim_date() -> avenue_mod_api::Date {
    let Some(sim) = ctx().try_simulator() else { return avenue_mod_api::Date::default() };
    let (mut year, mut month, mut day) = (0i32, 0i32, 0i32);
    sim.get_sim_date_fields(Some(&mut year), Some(&mut month), Some(&mut day), None, None);
    let (m, d, y) = (month.cast_unsigned(), day.cast_unsigned(), year.cast_unsigned());
    avenue_mod_api::Date {
        day_number: framework::date::JulianDate::to_jday(m, d, y),
        day: d.trunc::<u8>(),
        month: m.trunc::<u8>(),
        year: y,
    }
}

/// `SL::spMS2` as MessageServer2Interface.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Writes the bool as a single byte.
fn write_bool(os: &dyn OStream, b: bool) {
    os.set_uint8(u8::from(b));
}

/// Reads one byte and treats any non-zero value as true. A failed read yields false.
fn read_bool(is: &dyn IStream) -> bool {
    let mut t = 0u8;
    is.get_uint8(&mut t);
    t != 0
}

/// One 64-byte entry of the local vector built by `do_department_funding_changed`.
struct ObjectFunding {
    /// The property holder of the set.
    holder: Rc<dyn PropertyHolderInterface>,
    /// Copy of the budget simulator's `BudgetItem` (32 bytes).
    item: BudgetSimulator_BudgetItem,
    /// Whether it has already reached the limit (0 or the maximum) in the distribution.
    done: bool,
    /// The low 32 bits of the cost.
    cost: i32,
    /// The maximum, computed as `(int)floorf(cost * maximum + 0.5f)`.
    max: i32,
    /// `(int)floorf(local * cost + 0.5f)`, then the redistributed value.
    current: i32,
}

/// A funded object and its purpose.
type FundedObject = (ByAddress<Rc<dyn PropertyHolderInterface>>, u32);

/// Plain-data members of [`DepartmentBudget`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepartmentBudgetState {
    /// Init/Shutdown.
    pub initialized: bool,
    /// `department_id`.
    pub department_id: u32,
    /// The second argument of the name's string (instance).
    pub name_instance: u32,
    /// The first argument of the name's string (group).
    pub name_group: u32,
    /// `budget_group`.
    pub budget_group: u32,
    /// The funding percentage.
    pub funding_percentage: f32,
    /// The maximum percentage.
    pub max_allowed_funding_percentage: f32,
    /// `total_spending`.
    pub total_spending: i64,
    /// `is_fixed_funding`.
    pub is_fixed_funding: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DepartmentBudgetState>();
};

plain_state_accessors!(DepartmentBudget, st, {
    initialized / put_initialized: bool,
    department_id / put_department_id: u32,
    name_instance / put_name_instance: u32,
    name_group / put_name_group: u32,
    budget_group / put_budget_group: u32,
    funding_percentage / put_funding_percentage: f32,
    max_allowed_funding_percentage / put_max_allowed_funding_percentage: f32,
    total_spending / put_total_spending: i64,
    is_fixed_funding / put_is_fixed_funding: bool,
});

/// Dropping the department only destroys its two trees. It does not release the line items or the objects; Shutdown does that. In this port that is simply the drop of the fields.
pub struct DepartmentBudget {
    /// Self handle: `rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<DepartmentBudgetState>,
    /// The name.
    pub name: RefCell<EngineString>,
    /// A map from an unsigned integer to a line item.
    pub line_items: RefCell<BTreeMap<u32, Rc<LineItem>>>,
    /// A set of pairs of a property holder and an unsigned integer (object, purpose).
    pub funded_objects: RefCell<BTreeSet<FundedObject>>,
}

impl DepartmentBudget {
    /// The department budget behind an interface handle, read from this crate's typed slot. None when the handle is not a department this crate created.
    pub fn concrete_of(d: &Rc<dyn DepartmentBudgetInterface>) -> Option<Rc<DepartmentBudget>> {
        THREAD_STATE.with(|tls| tls.department_budgets.get(d))
    }

    /// Constructs with everything zeroed except the two percentages, which start at 1.0f: the first percentage's group is 0 and its value is 1.0, and the maximum is also 1.0.
    pub fn new() -> Rc<Self> {
        let d = Self::build();
        THREAD_STATE.with(|tls| tls.department_budgets.publish(&d));
        d
    }

    fn build() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            name: RefCell::new(EngineString::new()),
            st: RefCell::new(DepartmentBudgetState {
                initialized: false,
                department_id: 0,
                name_instance: 0,
                name_group: 0,
                budget_group: 0,
                funding_percentage: 1.0,
                max_allowed_funding_percentage: 1.0,
                total_spending: 0,
                is_fixed_funding: false,
            }),
            line_items: RefCell::new(BTreeMap::new()),
            funded_objects: RefCell::new(BTreeSet::new()),
        })
    }

    fn rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4DepartmentBudget outside an Rc")
    }

    /// O `this` como DepartmentBudgetInterface* (o que o original passa ao BudgetSimulatorInterface).
    fn iface(&self) -> Rc<dyn DepartmentBudgetInterface> {
        self.rc()
    }

    /// Copy of the map's items, in id order.
    fn items(&self) -> Vec<(u32, Rc<LineItem>)> {
        self.line_items.borrow().iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    /// Copy of the set's pairs, in the original's order.
    fn funded(&self) -> Vec<(Rc<dyn PropertyHolderInterface>, u32)> {
        self.funded_objects.borrow().iter().map(|(h, p)| (h.0.clone(), *p)).collect()
    }

    /// `map<unsigned, LineItem*>::operator[]` followed by use of the pointer: without the id, the original
    /// inserts a null and crashes when calling one of its methods. Here the panic is the crash.
    fn line_item_at(&self, id: u32) -> Rc<LineItem> {
        self.line_items.borrow().get(&id).cloned().expect("null item in the map (the original crashes)")
    }

    /// `set::find` of the pair (object, purpose). A null object is never in the set (the port does not insert null).
    fn has_funded(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, purpose: u32) -> bool {
        match holder {
            Some(h) => self.funded_objects.borrow().contains(&(ByAddress(h.clone()), purpose)),
            None => false,
        }
    }

    /// Sets the initialised flag and returns true.
    pub fn init(&self) -> bool {
        if !self.initialized() {
            self.put_initialized(true);
        }
        true
    }

    /// Clears the initialised flag if it is set. For each line item in the map, shuts the item down (clearing its own flag and releasing its department reference) and releases it, then empties the map. Then releases each object in the set and empties the set. Always returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        for (_, item) in self.items() {
            if item.initialized() {
                item.put_initialized(false);
                let dept = item.department.borrow_mut().take();
                drop(dept);
            }
            framework::refcount::release(&*item); // Drops this shutdown's reference to the item.
        }
        self.line_items.borrow_mut().clear();
        // Release each object: the drop of the Rc of the set.
        let set = std::mem::take(&mut *self.funded_objects.borrow_mut());
        drop(set);
        true
    }

    /// Stores the department ID.
    pub fn set_department_id(&self, id: u32) {
        self.put_department_id(id);
    }

    /// Sets the funding percentage. The value is clamped to [0, maximum]; NaN passes through unchanged. If funding is fixed, or the value is unchanged (ordered equality), nothing happens. Otherwise stores the new value and, for each item that is neither locally funded nor of type 1, sets its current expense to `(long)((float)full * pct + 0.5f)`, clamped to at least 0. If `notify` is set, calls `do_department_funding_changed`. At the end sends the `MSG_FUNDING_PERCENTAGE_CHANGED` message with `a3`.
    pub fn set_funding_percentage_ex(&self, pct: &Percentage, message_data: u32, notify: bool) {
        let p = pct.0;
        // Values below zero become zero; NaN is kept as is.
        let clamped_min = if p < 0.0 { 0.0 } else { p };
        // Values above the maximum are capped to it; NaN is kept.
        let max = self.max_allowed_funding_percentage();
        let clamped = if clamped_min > max { max } else { clamped_min };
        if self.is_fixed_funding() {
            return;
        }
        if self.funding_percentage() == clamped {
            return;
        }
        self.put_funding_percentage(clamped);
        // This exists only in Avenue: the mods hear that this department's lines are about to be recalculated for its
        // new funding, so a line they change now shows in its current expense at once. The event is never built when
        // no running mod listens; an edit made while the mods' own commands are carried out asks nobody again.
        let department = self.department_id();
        av_mods::site::budget_recalculating(|| avenue_mod_api::BudgetRecalculatingEvent {
            date: sim_date(),
            department: Some(department),
        });
        for (_, item) in self.items() {
            if LineItemInterface::is_local_funding_item(&*item) {
                continue;
            }
            if LineItemInterface::get_type(&*item).0 == 1 {
                continue;
            }
            let full = LineItemInterface::get_full_expenses(&*item);
            let r = cvttss2si64(full.to_f32_lossy() * clamped + 0.5);
            item.put_current_expenses(if r < 0 { 0 } else { r });
        }
        if notify {
            self.do_department_funding_changed();
        }
        self.send_budget_change_message(MSG_FUNDING_PERCENTAGE_CHANGED, message_data);
    }

    /// Redistributes the local funding of the objects in the set so that the total matches the department's percentage. Operation order and float widths are kept exactly so the results match bit for bit.
    pub fn do_department_funding_changed(&self) {
        if self.funded_objects.borrow().is_empty() {
            return;
        }
        // Fetches the budget simulator once, up front.
        let bsim = budget_sim();
        let mut v: Vec<ObjectFunding> = Vec::new();
        // r14d (sum of the 32-bit costs) and r12 (sum of the currents; only the low 32 bits count).
        let mut cost_sum: i32 = 0;
        let mut cur_sum: i32 = 0;
        // The local BudgetItem is only one; before each call only its `local_funding` is zeroed.
        let mut item = BudgetSimulator_BudgetItem::default();
        for (holder, purpose) in self.funded() {
            item.local_funding = 0.0;
            if !bsim.get_budget_item_for_purpose(Some(&holder), purpose, &mut item) {
                continue;
            }
            // Truncates the cost to its low 32 bits and converts it to a float.
            let cost = item.cost.trunc::<i32>();
            let costf = cost.to_f32_lossy();
            // Local funding × cost + 0.5, floored, converted to an integer.
            let current = floor_to_i32(item.local_funding * costf + 0.5);
            // Cost × maximum (read from the field now) + 0.5, floored, converted to an integer.
            let max = floor_to_i32(costf * self.max_allowed_funding_percentage() + 0.5);
            v.push(ObjectFunding { holder, item, done: false, cost, max, current });
            cur_sum = cur_sum.wrapping_add(current);
            cost_sum = cost_sum.wrapping_add(cost);
        }
        let count = v.len().trunc::<i32>();
        // Converts the cost sum to f32 for the target computation. The target is floor(pct × sum + 0.5), and the difference is taken in 32 bits.
        let sumf = cost_sum.to_f32_lossy();
        let target = floor_to_i32(self.funding_percentage() * sumf + 0.5);
        let mut diff = target.wrapping_sub(cur_sum);
        if diff != 0 && count != 0 {
            let mut ratio = diff.to_f32_lossy() / sumf;
            let mut remaining = count;
            'outer: loop {
                if count > 0 {
                    for e in &mut v {
                        if e.done {
                            continue;
                        }
                        let c = e.cost;
                        let x = c.to_f32_lossy() * ratio;
                        let cur = e.current;
                        let mut res;
                        if diff >= 0 {
                            // Rounds up with the 1.5 × 2^23 trick.
                            let bits = ((x + 0.5) + 12582912.0f32).to_bits().cast_signed();
                            let n = bits.wrapping_sub(0x4b40_0000);
                            let nm1 = bits.wrapping_add(0xb4bf_ffffu32.cast_signed());
                            res = if x == nm1.to_f32_lossy() { nm1 } else { n };
                            if res > diff {
                                res = diff;
                            }
                            if cur.wrapping_add(res) > e.max {
                                res = e.max.wrapping_sub(cur);
                                e.done = true;
                                remaining -= 1;
                                cost_sum = cost_sum.wrapping_sub(c);
                            }
                        } else {
                            // Rounds down with the same trick.
                            let bits = ((x + -0.5) + 12582912.0f32).to_bits().cast_signed();
                            let n = bits.wrapping_sub(0x4b40_0000);
                            let np1 = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
                            res = if x == np1.to_f32_lossy() { np1 } else { n };
                            if res < diff {
                                res = diff;
                            }
                            if cur.wrapping_add(res) < 0 {
                                res = cur.wrapping_neg();
                                e.done = true;
                                remaining -= 1;
                                cost_sum = cost_sum.wrapping_sub(c);
                            }
                        }
                        e.current = cur.wrapping_add(res);
                        diff = diff.wrapping_sub(res);
                        if diff == 0 {
                            break 'outer;
                        }
                    }
                }
                if diff == 0 {
                    break;
                }
                // The new ratio is the remaining difference over the remaining cost.
                ratio = diff.to_f32_lossy() / cost_sum.to_f32_lossy();
                if remaining == 0 {
                    break;
                }
            }
        }
        // The current expense of the locally funded items is reset to zero before being recalculated.
        for (_, li) in self.items() {
            if LineItemInterface::is_local_funding_item(&*li) {
                li.put_current_expenses(0);
            }
        }
        // Sets each object's new local percentage and its expense in the item.
        for e in &v {
            let pct = e.current.to_f32_lossy() / e.cost.to_f32_lossy();
            bsim.change_budget_item_local_funding(Some(&e.holder), e.item.index.cast_signed(), &Percentage(pct));
            let li = self.line_item_at(e.item.line_item_id);
            let s = LineItemInterface::get_current_expenses(&*li).wrapping_add(i64::from(e.current));
            li.put_current_expenses(if s < 0 { 0 } else { s });
        }
    }

    /// Notifies the budget simulator of the funding-percentage change and of the needed-funding change, then posts a change message to the message manager (flag 0). The message carries the given type, this department as the object and as the unknown, the department ID, and `a3`. The message's reference counting is handled by the `Rc`.
    pub fn send_budget_change_message(&self, msg_type: u32, payload: u32) {
        if msg_type == MSG_FUNDING_PERCENTAGE_CHANGED {
            budget_sim().funding_percentage_changed(Some(&self.iface()));
        } else if msg_type == MSG_NEEDED_FUNDING_CHANGED {
            budget_sim().needed_funding_changed(Some(&self.iface()));
        }
        // The two types with a payload (FundingPercentageChanged, NeededFundingChanged) share one
        // shape, and the caller may pass any type, so the FundingPercentageChanged layout fills the
        // slots and the type is the caller's. SetVoid1(this) is a stable handle (the object's
        // address in the Rc), never dereferenced.
        let m = StandardMessage::with_type(msg_type);
        <msg::FundingPercentageChanged as MessageId>::put(
            &msg::FundingPercentageChanged {
                budget_ptr: std::ptr::from_ref::<Self>(self) as u64,
                budget: Some(self.rc() as Rc<dyn DepartmentBudgetInterface>),
                department: self.department_id(),
                data3: payload,
            },
            &*m,
        );
        let m: MessageRef = m;
        sl_ms2().expect("SL::spMS2 null (the original crashes)").message_post(&m, false);
    }

    /// For a locally funded item of type 0, sums over each object in the set that has this item and this department, using its `BudgetItem` cost: `sum = (long)((float)sum + local * 100.0f * (float)cost)`. The current expense is `sum / 100`, at least 0.
    /// Original behaviour: the sum reads the buildings' live `BudgetItem` costs, but the item's full expenses are never resynced to them here. See `recalculate_all_line_item_current_expenses` for the monthly drift this causes.
    pub fn recalculate_line_item_current_expenses(&self, id: u32) {
        let li = self.line_item_at(id);
        if !LineItemInterface::is_local_funding_item(&*li) {
            return;
        }
        if LineItemInterface::get_type(&*li).0 != 0 {
            return;
        }
        let mut sum: i64 = 0;
        for (holder, _) in self.funded() {
            let mut v: Vec<BudgetSimulator_BudgetItem> = Vec::new();
            budget_sim().get_budget_item_info(Some(&holder), &mut v);
            for e in &v {
                if e.line_item_id == id && e.department_id == self.department_id() {
                    // Computes (local × 100) × cost, then adds it to the running sum in f32.
                    let prod = e.local_funding * 100.0 * e.cost.to_f32_lossy();
                    sum = cvttss2si64(sum.to_f32_lossy() + prod);
                }
            }
        }
        let q = sum / 100;
        li.put_current_expenses(if q < 0 { 0 } else { q });
    }
}

impl DepartmentBudgetInterface for DepartmentBudget {
    /// Returns the department ID.
    fn get_department_id(&self) -> i32 {
        self.department_id().cast_signed()
    }

    /// Copies the stored name into the caller's string.
    fn get_department_name(&self, out_name: &mut EngineString) {
        out_name.copy_from(&self.name.borrow());
    }

    /// Records `a0` and `a1`, then sets the name to the text they produce (`SLString(a0, a1, true)`).
    fn set_department_name(&self, name_group_id: u32, name_instance_id: u32) {
        self.put_name_group(name_group_id);
        self.put_name_instance(name_instance_id);
        let s = ::av_lib::sl_string::SLString::from_ids(name_group_id, name_instance_id, true);
        self.name.borrow_mut().copy_from(&s.string);
    }

    /// Returns the budget group.
    fn get_budget_group(&self) -> i32 {
        self.budget_group().cast_signed()
    }

    /// Sets the budget group.
    fn set_budget_group(&self, budget_group: u32) {
        self.put_budget_group(budget_group);
    }

    /// Returns whether funding is fixed.
    fn get_is_fixed_funding(&self) -> bool {
        self.is_fixed_funding()
    }

    /// Sets whether funding is fixed.
    fn set_fixed_funding(&self, fixed: bool) {
        self.put_is_fixed_funding(fixed);
    }

    /// Returns the funding percentage by value, read at the point of use.
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding_percentage())
    }

    /// Sets the funding percentage; the three-argument form is called with `true`.
    fn set_funding_percentage(&self, percentage: &Percentage, x: u32) {
        self.set_funding_percentage_ex(percentage, x, true);
    }

    /// Returns the maximum allowed funding percentage.
    fn get_max_allowed_funding_percentage(&self) -> Percentage {
        Percentage(self.max_allowed_funding_percentage())
    }

    /// Sets the maximum allowed funding percentage.
    fn set_max_allowed_funding_percentage(&self, percentage: &Percentage) {
        self.put_max_allowed_funding_percentage(percentage.0);
    }

    /// Returns the sum of the full expenses of all line items.
    fn get_ideal_monthly_funding(&self) -> i64 {
        let mut s: i64 = 0;
        for (_, li) in self.items() {
            s = s.wrapping_add(LineItemInterface::get_full_expenses(&*li));
        }
        s
    }

    /// Returns the sum of the current expenses of all line items.
    fn get_total_expenses(&self) -> i64 {
        let mut s: i64 = 0;
        for (_, li) in self.items() {
            s = s.wrapping_add(LineItemInterface::get_current_expenses(&*li));
        }
        s
    }

    /// Returns the sum of the income of all line items.
    fn get_total_income(&self) -> i64 {
        let mut s: i64 = 0;
        for (_, li) in self.items() {
            s = s.wrapping_add(LineItemInterface::get_income(&*li));
        }
        s
    }

    /// Creates a line item with the given id and local-funding flag, links it to this department and stores it under its id.
    /// The new item starts zeroed, with display flags set to 5 and its counter at 1.
    /// A previous item with the same id is orphaned.
    fn create_line_item(&self, line_item_id: u32, is_local: bool) -> Option<Rc<dyn LineItemInterface>> {
        let li = LineItem::with_id(line_item_id);
        *li.department.borrow_mut() = Some(self.rc());
        li.put_is_local_funding_item(is_local);
        self.line_items.borrow_mut().insert(line_item_id, li.clone());
        Some(li)
    }

    /// Creates a line item as `create_line_item` does, and names it after its building type id.
    fn create_line_item_for_building_type(
        &self,
        building_type_id: u32,
        is_local: bool,
    ) -> Option<Rc<dyn LineItemInterface>> {
        let li = self.create_line_item(building_type_id, is_local).expect("CreateLineItem does not return null");
        li.set_name(0, building_type_id);
        Some(li)
    }

    /// Removes the line item with the given id, if present: shuts it down (clearing its department link), releases it and erases it from the map.
    /// This is the only removal path. `read` never calls it, so line items whose building or plugin no longer exists survive a load (original behaviour; see `read`).
    /// A mod reaches it through its `RemoveLineItem` command.
    fn remove_line_item(&self, line_item_id: u32) {
        let Some(li) = self.line_items.borrow().get(&line_item_id).cloned() else { return };
        if li.initialized() {
            li.put_initialized(false);
            let dept = li.department.borrow_mut().take();
            drop(dept);
        }
        framework::refcount::release(&*li); // Releases the removed line item.
        self.line_items.borrow_mut().remove(&line_item_id);
    }

    /// Returns the line item with the given id, or none.
    fn get_line_item(&self, line_item_id: u32) -> Option<Rc<dyn LineItemInterface>> {
        self.line_items.borrow().get(&line_item_id).cloned().map(|li| li as Rc<dyn LineItemInterface>)
    }

    /// Fills the vector with the department's line items, clearing it first and reserving room for all of them; each item is added as a new reference.
    fn get_all_line_items(&self, out_line_items: &mut Vec<Rc<dyn LineItemInterface>>) {
        out_line_items.clear();
        out_line_items.reserve(self.line_items.borrow().len());
        for (_, li) in self.items() {
            out_line_items.push(li as Rc<dyn LineItemInterface>);
        }
    }

    /// Registers an object as locally funded for a purpose: looks up the purpose's budget item (result ignored), keeps a reference to the object and to its serializable interface, and adds the pair to the set.
    /// The cost increases the item's full expenses. Its current expenses increase by the percentage times the cost, truncated, and never below 0.
    /// Then the item's local funding is set to the department's percentage and the percentage-change handler runs.
    /// Re-adding a pair already in the set would leak one reference; here the extra reference is dropped, so only memory use differs.
    fn add_locally_funded_object(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, purpose: u32) {
        let mut item = BudgetSimulator_BudgetItem::default();
        budget_sim().get_budget_item_for_purpose(property_holder, purpose, &mut item);
        let h = property_holder.expect("null object (the original dereferences it)");
        self.funded_objects.borrow_mut().insert((ByAddress(h.clone()), purpose));
        let cost = item.cost;
        // A building-type item pruned as a phantom (by a mod's `RemoveLineItem` command)
        // comes back here the way the simulators create it on demand (residential/power: local funding, display flag
        // 2). The original would find it null and crash, but never prunes, so the guard is always on: with nothing
        // pruned it never runs.
        if !self.line_items.borrow().contains_key(&item.line_item_id) {
            let li = DepartmentBudgetInterface::create_line_item_for_building_type(self, item.line_item_id, true)
                .expect("CreateLineItemForBuildingType does not return null");
            li.set_display_flag(2, true);
        }
        let li = self.line_item_at(item.line_item_id);
        // Original behaviour: full expenses gain the cost at plop time and are not resynced to the exemplar's current cost afterwards.
        LineItemInterface::add_to_full_expenses(&*li, cost);
        // Multiplies the percentage by the cost in double precision and converts the result to a 64-bit integer by truncation.
        let pct = self.funding_percentage();
        let d = cvttsd2si64(f64::from(pct) * cost.to_f64_lossy());
        let s = LineItemInterface::get_current_expenses(&*li).wrapping_add(d);
        li.put_current_expenses(if s < 0 { 0 } else { s });
        let fp = Percentage(self.funding_percentage());
        budget_sim().change_budget_item_local_funding(property_holder, item.index.cast_signed(), &fp);
        budget_sim().funding_percentage_changed(Some(&self.iface()));
    }

    /// Does nothing unless the pair is in the set.
    /// Otherwise sets the object's local full funding to 0 for the purpose, releases the object and removes the pair.
    /// If the set is then empty and the ideal monthly funding is 0, the percentage resets to 100%.
    fn remove_locally_funded_object(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, purpose: u32) {
        if !self.has_funded(property_holder, purpose) {
            return;
        }
        // Original behaviour: the removal subtracts the stored budget-item cost from full expenses, not the exemplar's current cost, so a cost change while the building exists leaves full expenses stale.
        self.set_local_full_funding(property_holder, 0, purpose);
        let h = property_holder.expect("presente no set");
        self.funded_objects.borrow_mut().remove(&(ByAddress(h.clone()), purpose));
        if !self.funded_objects.borrow().is_empty() {
            return;
        }
        if self.get_ideal_monthly_funding() != 0 {
            return;
        }
        DepartmentBudgetInterface::set_funding_percentage(self, &PERCENTAGE_ONE_HUNDRED, 0);
    }

    /// Sets an object's local funding percentage.
    /// Does nothing if the percentage is outside [0, maximum] (NaN passes this check), if the object is not in the set, or if it has no budget item.
    /// The difference in the object's current expense (new percentage times cost, minus old, each rounded to nearest) is applied to the department's percentage relative to the ideal monthly funding.
    /// If there is a difference and the object is an occupant, notification message 0x6a5fd3fd is sent.
    /// Then the object's local funding is updated and its item recalculated. If the department percentage changed, it is set with the third argument `false`.
    fn set_local_funding_percent(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        percentage: &Percentage,
        purpose: u32,
    ) {
        let x = percentage.0;
        if 0.0 > x || x > self.max_allowed_funding_percentage() {
            return;
        }
        if !self.has_funded(property_holder, purpose) {
            return;
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if !budget_sim().get_budget_item_for_purpose(property_holder, purpose, &mut item) {
            return;
        }
        // Both products (percentage times 100 times cost, and local times 100 times cost) are computed in single precision, offset by 0.5 and floored to 32-bit integers.
        let costf = item.cost.to_f32_lossy();
        let new_cur = i64::from(floor_to_i32(x * 100.0 * costf + 0.5));
        let old_cur = i64::from(floor_to_i32(100.0 * item.local_funding * costf + 0.5));
        let diff = new_cur.wrapping_sub(old_cur);
        // -0x30 (o Percentage passado a SetFundingPercentage) e -0x34 (o novo percentual).
        let mut l56 = self.funding_percentage();
        let new_pct: f32;
        if diff == 0 {
            new_pct = self.funding_percentage();
        } else {
            let ideal = self.get_ideal_monthly_funding();
            if ideal == 0 {
                l56 = percentage.0;
                new_pct = percentage.0;
            } else {
                // The percentage times 100 times the ideal monthly funding is computed in single precision, offset by 0.5 and floored.
                // The new percentage is (difference plus that value) divided by the ideal monthly funding, times 0.01.
                let idealf = ideal.to_f32_lossy();
                let fp = self.funding_percentage();
                let c = i64::from(floor_to_i32(fp * 100.0 * idealf + 0.5));
                new_pct = diff.wrapping_add(c).to_f32_lossy() / idealf * 0.01;
                l56 = new_pct;
            }
            let h = property_holder.expect("presente no set");
            if let Some(occupant) = h.as_occupant() {
                sl_ms2()
                    .expect("SL::spMS2 null (the original crashes)")
                    .post(&msg::LocalFundingChanged { occupant: Some(occupant) }, false);
            }
        }
        budget_sim().change_budget_item_local_funding(property_holder, item.index.cast_signed(), percentage);
        self.recalculate_line_item_current_expenses(item.line_item_id);
        if new_pct == self.funding_percentage() {
            return;
        }
        self.set_funding_percentage_ex(&Percentage(l56), 0, false);
    }

    /// Sets an object's full funding cost for a purpose. Does nothing without the pair or its budget item.
    /// The cost change goes to the item's cost-change routine and to its full expenses. Its current expenses gain the local percentage times 100 times the change, floored, then divided by 100.
    /// The department's percentage becomes (its percentage times 100 times the ideal, rounded, plus that current gain) divided by (ideal plus the change), times 0.01; it is 1.0 if the divisor is zero.
    /// It is set with the third argument `false`, after notification message 0x8dac3e8.
    fn set_local_full_funding(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        full_cost: i64,
        purpose: u32,
    ) {
        if !self.has_funded(property_holder, purpose) {
            return;
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if !budget_sim().get_budget_item_for_purpose(property_holder, purpose, &mut item) {
            return;
        }
        let delta = full_cost.wrapping_sub(item.cost);
        budget_sim().change_budget_item_cost(property_holder, item.index.cast_signed(), full_cost);
        // Computed in single precision: local times 100 times the delta, offset by 0.5, floored to a 32-bit integer.
        let dcur = i64::from(floor_to_i32(item.local_funding * 100.0 * delta.to_f32_lossy() + 0.5));
        let ideal = self.get_ideal_monthly_funding();
        let tot = ideal.wrapping_add(delta);
        let new_pct = if tot == 0 {
            1.0
        } else {
            // The department percentage is read here from its shared cell.
            let fp = self.funding_percentage();
            let c = i64::from(floor_to_i32(fp * 100.0 * ideal.to_f32_lossy() + 0.5));
            c.wrapping_add(dcur).to_f32_lossy() / tot.to_f32_lossy() * 0.01
        };
        let li = self.line_item_at(item.line_item_id);
        LineItemInterface::add_to_full_expenses(&*li, delta);
        let cur = LineItemInterface::get_current_expenses(&*li);
        let s = (dcur / 100).wrapping_add(cur);
        li.put_current_expenses(if s < 0 { 0 } else { s });
        self.send_budget_change_message(MSG_NEEDED_FUNDING_CHANGED, 0);
        self.set_funding_percentage_ex(&Percentage(new_pct), 0, false);
    }

    /// Returns the object's local funding percentage from its budget item for the purpose; zero if the object or its item is missing.
    fn get_local_funding_percent(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
    ) -> Percentage {
        if !self.has_funded(property_holder, purpose) {
            return Percentage(0.0);
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if budget_sim().get_budget_item_for_purpose(property_holder, purpose, &mut item) {
            Percentage(item.local_funding)
        } else {
            Percentage(0.0)
        }
    }

    /// Returns the full funding cost from the object's budget item for the purpose; zero if the pair or its item is missing.
    fn get_local_full_funding(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, purpose: u32) -> i64 {
        if !self.has_funded(property_holder, purpose) {
            return 0;
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if budget_sim().get_budget_item_for_purpose(property_holder, purpose, &mut item) { item.cost } else { 0 }
    }

    /// Returns whether the object is in the locally funded set for the purpose.
    fn is_locally_funded_object_in_department(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
    ) -> bool {
        self.has_funded(property_holder, purpose)
    }

    /// Recalculates the current expense of the type-0 local-funding items from the objects' budget items, as `recalculate_line_item_current_expenses` does.
    /// If the effective percentage (100 times current over total) has drifted more than 0.5 from the configured one, and the absolute error exceeds the count plus 2, the percentage is adjusted (clamped to [0, maximum]) with `set_funding_percentage` and the third argument `true`.
    /// Original behaviour ('phantom slider'): full expenses only move when an object is added (cost at plop time) or its local full funding changes; demolition goes through `remove_locally_funded_object` with 0. When a mod changes a building type's exemplar cost while instances exist, the current expenses summed here no longer match full expenses, so the correction fires every month and drags funding toward 0 or the maximum. This function does not resync full expenses.
    fn recalculate_all_line_item_current_expenses(&self) {
        let mut m: BTreeMap<u32, i64> = BTreeMap::new();
        // A 32-bit counter, treated as unsigned.
        let mut count: u32 = 0;
        for (id, li) in self.items() {
            if LineItemInterface::is_local_funding_item(&*li) {
                if LineItemInterface::get_type(&*li).0 == 0 {
                    m.insert(id, 0);
                }
            } else {
                count = count.wrapping_add(1);
            }
        }
        for (holder, _) in self.funded() {
            let mut v: Vec<BudgetSimulator_BudgetItem> = Vec::new();
            budget_sim().get_budget_item_info(Some(&holder), &mut v);
            for e in &v {
                if e.department_id != self.department_id() {
                    continue;
                }
                if let Some(t) = m.get_mut(&e.line_item_id) {
                    // Each item contributes local funding times 100 times cost, computed in single precision and added to the running total.
                    let prod = e.local_funding * 100.0 * e.cost.to_f32_lossy();
                    *t = cvttss2si64((*t).to_f32_lossy() + prod);
                    count = count.wrapping_add(1);
                }
            }
        }
        for (id, total) in &m {
            let li = self.line_item_at(*id);
            // Current expenses are fetched and the result discarded.
            let _ = LineItemInterface::get_current_expenses(&*li);
            let q = *total / 100;
            li.put_current_expenses(if q < 0 { 0 } else { q });
        }
        let mut cur: i64 = 0;
        let mut full: i64 = 0;
        for (_, li) in self.items() {
            let c = LineItemInterface::get_current_expenses(&*li);
            let f = LineItemInterface::get_full_expenses(&*li);
            cur = cur.wrapping_add(c);
            full = full.wrapping_add(f);
        }
        if full <= 0 {
            return;
        }
        let curf = cur.to_f32_lossy();
        let fullf = full.to_f32_lossy();
        let actual = 100.0 * curf / fullf;
        let pct100 = self.funding_percentage() * 100.0;
        if !((actual - pct100).abs() > 0.5) {
            return;
        }
        let err = (curf + pct100 / -100.0 * fullf).abs();
        let lim = count.to_f32_lossy() + 2.0;
        if !(err > lim) {
            return;
        }
        // maxss/minss: o segundo operando vence em NaN.
        let clamped = if 0.0 > actual { 0.0 } else { actual };
        let mx = self.max_allowed_funding_percentage() * 100.0;
        let np = (if mx < clamped { mx } else { clamped }) * 0.01;
        self.set_funding_percentage_ex(&Percentage(np), 0, true);
    }

    /// Returns the total spending.
    fn get_total_spending(&self) -> i64 {
        self.total_spending()
    }

    /// Sets the total spending.
    fn set_total_spending(&self, total: i64) {
        self.put_total_spending(total);
    }

    /// Appends (without clearing the list first) the objects in the set with that purpose.
    fn get_locally_funded_items_by_purpose(
        &self,
        purpose: u32,
        out_property_holders: &mut Vec<Rc<dyn PropertyHolderInterface>>,
    ) {
        for (h, p) in self.funded() {
            if p == purpose {
                out_property_holders.push(h);
            }
        }
    }

    /// Returns whether any locally funded pair has that purpose.
    fn has_locally_funded_items_by_purpose(&self, purpose: u32) -> bool {
        self.funded_objects.borrow().iter().any(|(_, p)| *p == purpose)
    }
}

/// One line item of a department as a budget query reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineItemSnapshot {
    pub id: u32,
    /// The expense at full funding.
    pub full_expenses: i64,
    pub current_expenses: i64,
    pub income: i64,
}

impl DepartmentBudget {
    /// The department's line items, in id order.
    #[must_use]
    pub fn line_items_snapshot(&self) -> Vec<LineItemSnapshot> {
        self.items()
            .into_iter()
            .map(|(id, li)| LineItemSnapshot {
                id,
                full_expenses: li.full_expenses(),
                current_expenses: li.current_expenses(),
                income: li.income(),
            })
            .collect()
    }

    /// Sets the full (100 % funding) expense of line item `item`, as the game does when a cost changes
    /// (`set_full_expenses`), then recalculates the current expenses of every line item. False, and nothing changes,
    /// when the department has no such item.
    pub fn set_line_item_full_expenses(&self, item: u32, amount: i64) -> bool {
        let Some(li) = self.line_items.borrow().get(&item).cloned() else { return false };
        LineItemInterface::set_full_expenses(&*li, amount);
        DepartmentBudgetInterface::recalculate_all_line_item_current_expenses(self);
        true
    }

    /// Removes line item `item` ([`DepartmentBudgetInterface::remove_line_item`]); whether it was there. A building
    /// of its type that comes back re-creates it (`add_locally_funded_object`).
    pub fn remove_line_item(&self, item: u32) -> bool {
        let present = self.line_items.borrow().contains_key(&item);
        DepartmentBudgetInterface::remove_line_item(self, item);
        present
    }

    /// Reads the department from a save. Versions above 10 fail (returns false). Versions before 10 store percentages on a 0..100 scale, which are multiplied by 0.01.
    /// Line items are read and entered into the map by their id. Objects are read into the set with their purpose. If the name fields are present, the name is read from them.
    /// Returns true if the stream has no error.
    /// Values the save does not set (version, floats, counts, purpose) start at zero. A null object in the save is skipped rather than entered as a null pointer. Objects are not resolved yet at this point.
    /// Original behaviour ('phantom budget items'): every saved line item is entered by id with no check that its building type still has an exemplar or a locally funded object. Such items stay, and are saved again, until an explicit `remove_line_item` erases them.
    pub fn read_checked(&self, is: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version: u16 = 0;
        is.get_uint16(&mut version);
        if version > 10 {
            return Err(LoadError::UnsupportedVersion { expected: 10, got: u32::from(version) });
        }
        self.put_initialized(read_bool(is));
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_department_id(u);
        is.get_gz_str(&mut self.name.borrow_mut());
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_budget_group(u);
        let mut f = 0f32;
        if version >= 10 {
            is.get_float32(&mut f);
            self.put_funding_percentage(f);
            is.get_float32(&mut f);
            self.put_max_allowed_funding_percentage(f);
        } else {
            is.get_float32(&mut f);
            self.put_funding_percentage(f * 0.01);
            is.get_float32(&mut f);
            self.put_max_allowed_funding_percentage(0.01 * f);
        }
        let mut t = 0i64;
        is.get_sint64(&mut t);
        self.put_total_spending(t);
        self.put_is_fixed_funding(read_bool(is));
        let s = is;
        let mut count = 0u32;
        is.get_uint32(&mut count);
        for _ in 0..count {
            let out: Option<Rc<dyn LineItemInterface>> =
                ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let li = out.expect("null item in the save (the original crashes in GetID)");
            let id = li.get_id().cast_unsigned();
            let li = LineItem::concrete_of(&li).expect("a cISC4LineItem that is not a cSC4LineItem");
            self.line_items.borrow_mut().insert(id, li);
        }
        is.get_uint32(&mut count);
        let mut purpose = 0u32;
        for _ in 0..count {
            let out: Option<Rc<dyn PropertyHolderInterface>> =
                ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            is.get_uint32(&mut purpose);
            if let Some(h) = out {
                self.funded_objects.borrow_mut().insert((ByAddress(h), purpose));
            }
        }
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_name_instance(u);
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_name_group(u);
        if self.name_instance() != 0 && self.name_group() != 0 {
            let sl = ::av_lib::sl_string::SLString::from_ids(self.name_group(), self.name_instance(), true);
            self.name.borrow_mut().copy_from(&sl.string);
        }
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for DepartmentBudget {
    /// Writes the department in save format version 10: a further field, id, name, group, the two percentages, total spending, fixed flag, the line items (count, then each), the objects (count, then each with its purpose), and two more fields.
    /// Returns true if the stream has no error.
    fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(10);
        write_bool(os, self.initialized());
        os.set_uint32(self.department_id());
        os.set_gz_str(&self.name.borrow());
        os.set_uint32(self.budget_group());
        os.set_float32(self.funding_percentage());
        os.set_float32(self.max_allowed_funding_percentage());
        os.set_sint64(self.total_spending());
        write_bool(os, self.is_fixed_funding());
        let items = self.items();
        os.set_uint32(items.len().trunc::<u32>());
        let s = os;
        for (_, li) in &items {
            ::av_lib::load_save::write_serializable_rc(s, Some(li));
        }
        let funded = self.funded();
        os.set_uint32(funded.len().trunc::<u32>());
        for (h, p) in &funded {
            ::av_lib::load_save::write_serializable_rc(s, Some(h));
            os.set_uint32(*p);
        }
        os.set_uint32(self.name_instance());
        os.set_uint32(self.name_group());
        !os.get_error()
    }

    /// Boolean form of `DepartmentBudget::read_checked` for the stream contract.
    fn read(&self, is: &dyn IStream) -> bool {
        self.read_checked(is).is_ok()
    }

    framework::gzclsid! {
        /// Returns the class identifier 0xe990bffc for this type.
        return CLSID_DEPARTMENT_BUDGET
    }
}

impl Object for DepartmentBudget {
    // InterfaceId lookup matches, in order: Serializable, the class identifier 0xe990bffc (this concrete class), 1, and DepartmentBudgetInterface.
    // Reference counting is left to Rc and the trait defaults; the count is not behaviour.
    framework::interfaces! { DepartmentBudget {
        dyn Serializable,
        struct DepartmentBudget,
        dyn Object,
        dyn DepartmentBudgetInterface,
    } }
}

/// Plain-data members of [`LineItem`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineItemState {
    /// Set to 1 on creation; the department's Shutdown/RemoveLineItem clears it when releasing
    /// `department`.
    pub initialized: bool,
    /// The second argument of `SetName`.
    pub name_instance: u32,
    /// The first argument of `SetName`.
    pub name_group: u32,
    /// Whether the name needs to be rebuilt (Read marks it, `GetName` rebuilds it).
    pub name_dirty: bool,
    /// `secondary_info_field`.
    pub secondary_info_field: i64,
    /// `full_expenses`.
    pub full_expenses: i64,
    /// `current_expenses`.
    pub current_expenses: i64,
    /// `income`.
    pub income: i64,
    /// `id`.
    pub id: u32,
    /// `display_flags`.
    pub display_flags: u32,
    /// `is_local_funding_item`.
    pub is_local_funding_item: bool,
    /// Line item type, of the `LineItem_LineItemType` enum.
    pub type_: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<LineItemState>();
};

plain_state_accessors!(LineItem, st, {
    initialized / put_initialized: bool,
    name_instance / put_name_instance: u32,
    name_group / put_name_group: u32,
    name_dirty / put_name_dirty: bool,
    secondary_info_field / put_secondary_info_field: i64,
    full_expenses / put_full_expenses: i64,
    current_expenses / put_current_expenses: i64,
    income / put_income: i64,
    id / put_id: u32,
    display_flags / put_display_flags: u32,
    is_local_funding_item / put_is_local_funding_item: bool,
    type_ / put_type_: u32,
});

/// Dropping the item releases its department reference and name; Rust's field drop handles this.
pub struct LineItem {
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<LineItemState>,
    /// The name.
    pub name: RefCell<EngineString>,
    /// The count used by `AddRef` and Release.
    pub ref_count: framework::refcount::RefCount,
    /// The department, held with `AddRef`.
    pub department: RefCell<Option<Rc<DepartmentBudget>>>,
}

impl LineItem {
    /// Constructs an item with the given id: everything zeroed, display flags set to 5, and reference count 1.
    pub fn with_id(id: u32) -> Rc<Self> {
        let li = Self::new();
        li.put_initialized(true);
        li.ref_count.set(1);
        li.put_id(id);
        li
    }

    /// The line item behind an interface handle, read from this crate's typed slot. None when the handle is not a line item this crate created.
    pub fn concrete_of(li: &Rc<dyn LineItemInterface>) -> Option<Rc<LineItem>> {
        THREAD_STATE.with(|tls| tls.line_items.get(li))
    }

    /// Default constructor: empty name, everything zeroed (including the counter and id), display flags set to 5.
    pub fn new() -> Rc<Self> {
        let li = Self::build();
        THREAD_STATE.with(|tls| tls.line_items.publish(&li));
        li
    }

    fn build() -> Rc<Self> {
        Rc::new(Self {
            name: RefCell::new(EngineString::new()),
            ref_count: framework::refcount::RefCount::new(0),
            department: RefCell::new(None),
            st: RefCell::new(LineItemState {
                initialized: false,
                name_instance: 0,
                name_group: 0,
                name_dirty: false,
                secondary_info_field: 0,
                full_expenses: 0,
                current_expenses: 0,
                income: 0,
                id: 0,
                display_flags: 5,
                is_local_funding_item: false,
                type_: 0,
            }),
        })
    }

    fn dept(&self) -> Rc<DepartmentBudget> {
        self.department.borrow().clone().expect("department null at +0x80 (the original crashes)")
    }
}

impl LineItemInterface for LineItem {
    /// Returns the item's id.
    fn get_id(&self) -> i32 {
        self.id().cast_signed()
    }

    /// Returns the line item type.
    fn get_type(&self) -> LineItem_LineItemType {
        LineItem_LineItemType(self.type_())
    }

    /// Sets the line item type.
    fn set_type(&self, line_item_type: LineItem_LineItemType) {
        self.put_type_(line_item_type.0);
    }

    /// If the name is marked stale, rebuilds it from the stored ids and clears the mark.
    /// Then copies the name into the output.
    fn get_name(&self, out_name: &mut EngineString) {
        if self.name_dirty() {
            self.set_name(self.name_group(), self.name_instance());
            self.put_name_dirty(false);
        }
        out_name.copy_from(&self.name.borrow());
    }

    /// Stores the two ids. When the first id is 0, the name is the building name looked up by the second id from the building development simulation service.
    /// Otherwise the name is the text of an `SLString` built from both ids.
    fn set_name(&self, name_group: u32, name_instance: u32) {
        self.put_name_group(name_group);
        self.put_name_instance(name_instance);
        if name_group == 0 {
            let bds = ctx().building_development_sim();
            let n = bds.get_building_name(name_instance);
            self.name.borrow_mut().copy_from(&n);
        } else {
            let s = ::av_lib::sl_string::SLString::from_ids(name_group, name_instance, true);
            self.name.borrow_mut().copy_from(&s.string);
        }
    }

    /// Returns the secondary info field.
    fn get_secondary_info_field(&self) -> i64 {
        self.secondary_info_field()
    }

    /// Sets the secondary info field.
    fn set_secondary_info_field(&self, info_field: i64) {
        self.put_secondary_info_field(info_field);
    }

    /// Returns the full expenses amount.
    fn get_full_expenses(&self) -> i64 {
        self.full_expenses()
    }

    /// Returns the current expenses amount.
    fn get_current_expenses(&self) -> i64 {
        self.current_expenses()
    }

    /// Stores the full expenses. Unless this is a local funding item, current expenses become the full amount scaled by the department's funding percentage (truncated to an integer).
    /// Then notifies the department (message 0x8dac3e8).
    fn set_full_expenses(&self, full_expenses: i64) {
        self.put_full_expenses(full_expenses);
        let dept = self.dept();
        if !self.is_local_funding_item() {
            let fp = DepartmentBudgetInterface::get_funding_percentage(&*dept).0;
            self.put_current_expenses(cvttsd2si64(f64::from(fp) * full_expenses.to_f64_lossy()));
        }
        dept.send_budget_change_message(MSG_NEEDED_FUNDING_CHANGED, 0);
    }

    /// Adds a0 to the full expenses via `SetFullExpenses`.
    fn add_to_full_expenses(&self, amount: i64) {
        self.set_full_expenses(amount.wrapping_add(self.full_expenses()));
    }

    /// Returns the income.
    fn get_income(&self) -> i64 {
        self.income()
    }

    /// Sets income, clamped to be non-negative; notifies the department (message 0x8dac3e8).
    fn set_income(&self, income: i64) {
        self.put_income(if income < 0 { 0 } else { income });
        self.dept().send_budget_change_message(MSG_NEEDED_FUNDING_CHANGED, 0);
    }

    /// Adds a0 to income with no clamping; notifies the department (message 0x8dac3e8).
    fn add_to_income(&self, amount: i64) {
        self.put_income(self.income().wrapping_add(amount));
        self.dept().send_budget_change_message(MSG_NEEDED_FUNDING_CHANGED, 0);
    }

    /// Returns the display flags.
    fn get_display_flags(&self) -> i32 {
        self.display_flags().cast_signed()
    }

    /// Sets or clears the given display flag bits, depending on the bool.
    fn set_display_flag(&self, bits: u32, enabled: bool) {
        let f = self.display_flags();
        self.put_display_flags(if enabled { f | bits } else { !bits & f });
    }

    /// Returns whether this is a local funding item.
    fn is_local_funding_item(&self) -> bool {
        self.is_local_funding_item()
    }

    fn write(&self, ostream: &dyn OStream) -> bool {
        Serializable::write(self, ostream)
    }

    fn read(&self, istream: &dyn IStream) -> bool {
        Serializable::read(self, istream)
    }

    /// Returns the class identifier 0xaa313c9f.
    fn get_gzclsid(&self) -> i32 {
        CLSID_LINE_ITEM.cast_signed()
    }
}

impl LineItem {
    /// Returns false if the version is not 4.
    /// Reads fields in the same order as Write; the type is read as 16 bits. Releases the old department and reads the new one as a serialized object of class 0xe990bffc.
    /// Marks the name as stale so the next name read rebuilds it.
    /// Returns true if the stream reports no error.
    pub fn read_checked(&self, is: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version: u16 = 0;
        is.get_uint16(&mut version);
        if version != 4 {
            return Err(LoadError::UnsupportedVersion { expected: 4, got: u32::from(version) });
        }
        is.get_gz_str(&mut self.name.borrow_mut());
        let mut v = 0i64;
        is.get_sint64(&mut v);
        self.put_secondary_info_field(v);
        is.get_sint64(&mut v);
        self.put_full_expenses(v);
        is.get_sint64(&mut v);
        self.put_current_expenses(v);
        is.get_sint64(&mut v);
        self.put_income(v);
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_id(u);
        is.get_uint32(&mut u);
        self.put_display_flags(u);
        self.put_is_local_funding_item(read_bool(is));
        let mut t: u16 = 0;
        is.get_uint16(&mut t);
        self.put_type_(u32::from(t));
        let old = self.department.borrow_mut().take();
        drop(old);
        let s = is;
        let out: Option<Rc<DepartmentBudget>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.department.borrow_mut() = out;
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_name_instance(u);
        let mut u = 0u32;
        is.get_uint32(&mut u);
        self.put_name_group(u);
        self.put_name_dirty(true);
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for LineItem {
    /// Writes version 4 as a 16-bit value, then the name, the four 64-bit values, id, display flags, local funding flag, the type as 16 bits, the serialized department, and the two name ids.
    /// Returns true if the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(4);
        os.set_gz_str(&self.name.borrow());
        os.set_sint64(self.secondary_info_field());
        os.set_sint64(self.full_expenses());
        os.set_sint64(self.current_expenses());
        os.set_sint64(self.income());
        os.set_uint32(self.id());
        os.set_uint32(self.display_flags());
        write_bool(os, self.is_local_funding_item());
        os.set_uint16(self.type_().trunc::<u16>());
        let dept = self.department.borrow().clone();
        let s = os;
        ::av_lib::load_save::write_serializable_rc(s, dept.as_ref());
        os.set_uint32(self.name_instance());
        os.set_uint32(self.name_group());
        !os.get_error()
    }

    /// Boolean form of `LineItem::read_checked` for the stream contract.
    fn read(&self, is: &dyn IStream) -> bool {
        self.read_checked(is).is_ok()
    }

    framework::gzclsid! {
        return CLSID_LINE_ITEM
    }
}

impl Object for LineItem {
    // InterfaceId lookup and reference counting: `add_ref` increments the count. `release` decrements it when the count is at least 2 and returns; otherwise it drops the department reference and returns 0.
    // The memory is the Rc's; here only the department reference is released.
    framework::interfaces! { LineItem [ref_count => |o| drop(o.department.borrow_mut().take())] {
        dyn Object,
        dyn Serializable,
        dyn LineItemInterface,
        // Unlike the original game, the concrete class sits under an IID that exists only in Avenue
        // (its CLSID is the line item interface's IID, so it cannot key the face). Only the
        // department's Read asks it, where the original game casts the line item interface pointer
        // it read to the concrete class.
        struct LineItem,
    } }
}

/// An IID that exists only in Avenue, for the concrete line item face (see its interface lookup):
/// not in the original binary.
pub const IID_PORT_LINE_ITEM: u32 = 0xffff_0c20;

impl framework::object::InterfaceId for LineItem {
    const IID: u32 = IID_PORT_LINE_ITEM;
}
framework::role_slot!(LineItem);

impl LineItem {
    /// Whether this is a building-type line: one created for a building type
    /// ([`DepartmentBudgetInterface::create_line_item_for_building_type`], or read from a save that had one), named
    /// after its own id as a building (name group 0, name instance the id). The game creates such a line again when a
    /// building of its type is funded (`add_locally_funded_object` and the simulators' own lookups). Every other line
    /// is one a simulator created for itself under a fixed id; it reads that line on every pass and never creates it
    /// again.
    #[must_use]
    pub fn is_building_type_line(&self) -> bool {
        let id = self.id();
        id != 0 && self.name_group() == 0 && self.name_instance() == id
    }
}

/// The removal of a line item a mod asks for (`Economy::RemoveLineItem`): line `item` of `department`, only when it
/// is a building-type line ([`LineItem::is_building_type_line`]). `Ok(true)` when it was removed, `Ok(false)` when
/// the department has no such line. The game's own removals do not come here.
///
/// # Errors
/// [`avenue_mod_api::support::SIMULATOR_LINE`] for any other line (a line this crate did not make counts as one),
/// which stays as it was.
pub fn remove_line_item_for_mod(department: &dyn DepartmentBudgetInterface, item: u32) -> Result<bool, &'static str> {
    let Some(line) = department.get_line_item(item) else { return Ok(false) };
    if !LineItem::concrete_of(&line).is_some_and(|line| line.is_building_type_line()) {
        return Err(avenue_mod_api::support::SIMULATOR_LINE);
    }
    department.remove_line_item(item);
    Ok(true)
}

#[cfg(test)]
mod tests_basics;
#[cfg(test)]
mod tests_recalculate;
