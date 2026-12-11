//! The parks (buildings of occupant group 0x1006) and the zoos (group 0x1702).
//! The parks pay their monthly cost into the parks department's line items. While the department's funding is at or below the threshold (25%), the park lots are set to condition 2, and they go back to 0 when funding rises again. Every month a zoo may let its animals out ("zoomanji"). The chance is the response curve evaluated at the funding, drawn with the manager's own random generator.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::{read_occupant_list, write_occupant_list};
use av_iface::*;
use framework::cast::*;
use framework::message2::{
    Message2 as Msg2, MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef,
};
use framework::random::RandomSuper;

/// Class ID returned by `GetCLSID`: 0xaa3fe6bc, which is also the park manager interface's ID.
pub const PARK_MANAGER_CLSID: u32 = 0xaa3f_e6bc;
/// Interface ID of `MessageTarget2Interface`, matched in `query_interface`.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID of `Serializable`, matched in `query_interface`.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Message for an occupant being inserted. The manager subscribes to it on init and handles it in `do_message`.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// The simulator's monthly message to its agents (`DoMessage`: `DoMonthlySimulation`).
pub const MSG_MONTHLY_SIMULATION: u32 = <msg::GraphsView as MessageId>::ID;
/// The message posted by `begin_zoo_escape`.
pub const MSG_ZOO_ESCAPE: u32 = <msg::ZooEscape as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::OccupantInserted, msg::OccupantRemoved];
/// The property whose presence makes `DoMessage` ignore an inserted/removed occupant.
pub const PROP_IGNORED_OCCUPANT: u32 = 0x0292_44db;
/// Occupant type value reported for buildings.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Occupant groups: parks and zoos.
pub const OCCUPANT_GROUP_PARK: u32 = 0x1006;
pub const OCCUPANT_GROUP_ZOO: u32 = 0x1702;
/// The parks department (Init: `GetDepartmentBudget` / CreateDepartmentBudget(id, group)).
pub const PARKS_DEPARTMENT_ID: u32 = 0x8a42_60a6;
pub const PARKS_DEPARTMENT_GROUP: u32 = 0x6a35_7b96;
/// SetDepartmentName(group, instance) of a newly created parks department.
pub const PARKS_DEPARTMENT_NAME: (u32, u32) = (0x6a3f_f01c, 0xca49_375e);
/// `GetBudgetItemForPurpose`'s purpose for the park's monthly cost.
pub const BUDGET_PURPOSE_PARK: u32 = 0xca63_9989;
/// The exemplar key holding the tuning parameters, read by `read_tuning_params`: type 0x67cd5fa16534284a, instance 0x8a4805bc.
pub const K_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x67cd_5fa1, instance_id: 0x8a48_05bc };
/// Its properties: the funding threshold (`threshold`) and the zoo escape curve (`curve`).
pub const PROP_FUNDING_THRESHOLD: u32 = 0xca48_0830;
pub const PROP_ZOO_ESCAPE_CURVE: u32 = 0x4a66_76ad;
/// The default curve used when the property is missing: (0, 50), (100, 1).
pub const DEFAULT_ZOO_ESCAPE_CURVE: [(f32, f32); 2] = [(0.0, 50.0), (100.0, 1.0)];
/// The constructor's threshold: 1048576000 = 0.25f.
pub const DEFAULT_FUNDING_THRESHOLD: f32 = 0.25;
/// Lot conditions `DoMonthlySimulation` sets on the park lots.
pub const PARK_CONDITION_UNDERFUNDED: u32 = 2;
pub const PARK_CONDITION_NORMAL: u32 = 0;
/// Registers the agent with the default name, kind, and flags.
pub const AGENT_NAME: &str = "cSC4ParkManager";
pub const AGENT_KIND: i32 = 6;
pub const AGENT_FLAGS: u32 = 2;
/// The automata group `BeginZooEscape` starts on the zoo (EngineString built inline: "zoomanji").
pub const ZOO_ESCAPE_AUTOMATA: &str = "zoomanji";

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The `get_void1` message of the occupant messages, as an occupant.
fn msg_occupant(msg: &dyn Msg2) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(msg)
}

/// Helper that reads a percentage property from a property holder into the output value.
fn get_property_percentage(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(&**h, id, &mut out).then_some(out)
}

/// Evaluates a response curve at an input value. The av_iface curve type has no such method yet, so the value is computed from the stored points, the same way as in `growth_developer.rs`.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

fn empty_budget_item() -> BudgetSimulator_BudgetItem {
    // Only one field is zeroed here. The remaining fields are filled in by `get_budget_item_for_purpose` when it returns true.
    BudgetSimulator_BudgetItem {
        department_id: 0,
        line_item_id: 0,
        purpose: 0,
        _pad: 0,
        cost: 0,
        index: 0,
        local_funding: 0.0,
    }
}

/// An ordered list, front to back. An entry is null only after a read whose id did not resolve.
pub type OccupantList = Vec<Option<Rc<dyn OccupantInterface>>>;

/// `std::list::remove(value)`: every node equal to `occ` is erased.
fn remove_all(list: &mut OccupantList, occ: &Rc<dyn OccupantInterface>) {
    list.retain(|o| !o.as_ref().is_some_and(|o| Rc::ptr_eq(o, occ)));
}

pub struct ParkManager {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Init done.
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Whether `read_tuning_params` has already run.
    pub tuning_read: Cell<bool>,
    /// Whether the parks are underfunded (lots set to condition 2).
    pub underfunded: Cell<bool>,
    /// A list of the parks (size is tracked in the list itself).
    pub parks: RefCell<OccupantList>,
    /// A list of the zoos (size is tracked in the list itself).
    pub zoos: RefCell<OccupantList>,
    /// The city (`SL::spCity`, shared reference).
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The budget simulator (`SL::spBudgetSim`, shared reference).
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The message server (`SL::spMS2`, shared reference).
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The parks department (shared reference).
    pub department: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// The lot manager (`SL::spLotManager`, shared reference).
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The funding percentage at or below which the parks are underfunded.
    pub threshold: Cell<f32>,
    /// Zoo escape chance (percent) by funding (percent), a response curve.
    pub curve: RefCell<ResponseCurve>,
    /// A random number generator, seeded from the clock as the original.
    pub random: RefCell<RandomSuper>,
}

impl ParkManager {
    /// Starts with the state flags and counters at zero, both lists empty, and the city, budget, lot-manager and related handles unset. The threshold is 0.25 and the response curve is the default. The random generator is seeded with -1, meaning from the time and clock.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            tuning_read: Cell::new(false),
            underfunded: Cell::new(false),
            parks: RefCell::new(Vec::new()),
            zoos: RefCell::new(Vec::new()),
            city: RefCell::new(None),
            budget_sim: RefCell::new(None),
            ms2: RefCell::new(None),
            department: RefCell::new(None),
            lot_manager: RefCell::new(None),
            threshold: Cell::new(DEFAULT_FUNDING_THRESHOLD),
            curve: RefCell::new(ResponseCurve::new()),
            random: RefCell::new(RandomSuper::new(u32::MAX)),
        })
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn budget(&self) -> Rc<dyn BudgetSimulatorInterface> {
        self.budget_sim.borrow().clone().expect("cSC4ParkManager+0x60 (spBudgetSim) null (the original crashes)")
    }

    /// Loads the tuning parameters from the exemplar `K_TUNING_KEY` through the resource manager, which is not null-checked. Returns false if the exemplar is absent.
    /// Otherwise sets the threshold from property 0xca480830 and the response curve from property 0x4a6676ad. If that property is missing, the curve falls back to the default points (0, 50), (100, 1). Returns true.
    pub fn read_tuning_params(&self) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not check)");
        let Some(ex) =
            rm.get_resource(&K_TUNING_KEY, IID_ISC_RES_EXEMPLAR).and_then(|a| a.role::<dyn ResExemplarInterface>())
        else {
            return false;
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)");
        let mut t = Percentage(self.threshold.get());
        if let Some(v) = get_property_percentage(&h, PROP_FUNDING_THRESHOLD) {
            t = v;
        }
        self.threshold.set(t.0);
        if let Some(p) = h.get_property(PROP_ZOO_ESCAPE_CURVE) {
            self.curve.borrow_mut().set_response_curve_data_from_property(Some(&*p));
        } else {
            let pts: Vec<GridPoint<f32>> = DEFAULT_ZOO_ESCAPE_CURVE.iter().map(|&(x, y)| GridPoint { x, y }).collect();
            self.curve.borrow_mut().set_response_curve_data(&pts);
        }
        // The exemplar's release is the Rc's drop.
        true
    }

    /// Runs once. Reads the tuning parameters on the first call.
    /// Takes a reference to the city and the budget simulator if not already held. Gets the parks department, or creates it with its name and a maximum funding of 100%, and keeps a reference to it. Takes the lot manager and the MS2 messaging service, and subscribes to notifications 0x99ef1142 and 0x99ef1143.
    /// Finally registers as an agent with the city's simulator under the name "cSC4ParkManager". Returns true.
    pub fn init_impl(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        if !self.tuning_read.get() {
            self.read_tuning_params();
            self.tuning_read.set(true);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.budget_sim.borrow().is_none() {
            *self.budget_sim.borrow_mut() = Some(ctx().budget_sim());
        }
        let budget = self.budget();
        let dept = if let Some(d) = budget.get_department_budget(PARKS_DEPARTMENT_ID) {
            d
        } else {
            let d = budget
                .create_department_budget(PARKS_DEPARTMENT_ID, PARKS_DEPARTMENT_GROUP)
                .expect("CreateDepartmentBudget null (the original crashes)");
            d.set_department_name(PARKS_DEPARTMENT_NAME.0, PARKS_DEPARTMENT_NAME.1);
            d.set_max_allowed_funding_percentage(&Percentage(1.0));
            d
        };
        *self.department.borrow_mut() = Some(dept);
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = Some(ctx().lot_manager());
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original crashes)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = self.as_target() {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
        }
        let sim = ctx().simulator();
        sim.add_agent(self.as_target().as_ref(), AGENT_KIND, &EngineString::from_str(AGENT_NAME), AGENT_FLAGS);
        true
    }

    /// Releases each entry at the front of the list and removes it, until the list is empty. A null entry is not handled and would fail.
    pub fn release_occupant_list(list: &mut OccupantList) {
        for o in list.drain(..) {
            o.expect("null occupant in the list (the original's Release crashes)");
        }
    }

    /// Runs once. Releases both lists. Removes the agent from the city's simulator, removes the two notifications and releases the MS2 service.
    /// Then releases and clears the lot manager, the department, the budget simulator and the city. Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        Self::release_occupant_list(&mut self.parks.borrow_mut());
        Self::release_occupant_list(&mut self.zoos.borrow_mut());
        let sim = ctx().city().get_simulator().expect("GetSimulator null (the original crashes)");
        sim.remove_agent_by_target(self.as_target().as_ref());
        if let Some(ms2) = self.ms2.borrow_mut().take()
            && let Some(t) = self.as_target()
        {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        self.lot_manager.borrow_mut().take();
        self.department.borrow_mut().take();
        self.budget_sim.borrow_mut().take();
        self.city.borrow_mut().take();
        true
    }

    /// Writes format version 2, then the parks and the zoos. Returns false if the stream reports an error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        write_occupant_list(s, &self.parks.borrow());
        write_occupant_list(s, &self.zoos.borrow());
        !s.get_error()
    }

    /// Reads the format version, which must be 2, then the parks and the zoos. Returns false if the stream reports an error.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        read_occupant_list(s, &mut self.parks.borrow_mut())
            && read_occupant_list(s, &mut self.zoos.borrow_mut())
            && !s.get_error()
    }

    /// Finds the lot containing the occupant. Takes the occupant's position and converts it to a cell, or uses -1 for both coordinates if the position cannot be written. Then asks the lot manager for the lot at that cell, without creating one.
    pub fn get_lot_where_occupant_resides(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<dyn LotInterface>> {
        let occ = occ.expect("null occupant (the original crashes)");
        let (mut x, mut z) = (-1i32, -1i32);
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let city = self.city.borrow().clone().expect("cSC4ParkManager+0x58 (spCity) null (the original crashes)");
        city.position_to_cell(pos[0], pos[2], &mut x, &mut z);
        let lm =
            self.lot_manager.borrow().clone().expect("cSC4ParkManager+0x78 (spLotManager) null (the original crashes)");
        lm.get_lot(x, z, false)
    }

    /// If there are zoos, picks one uniformly at random. An empty entry does nothing.
    /// Otherwise posts an escape message with this manager's address as data 1 (an identity) and the zoo as the object. If the city has an automata controller manager, it adds "zoomanji" controllers for the zoo's occupant group.
    pub fn begin_zoo_escape(&self) {
        let n = self.zoos.borrow().len().trunc::<u32>();
        if n == 0 {
            return;
        }
        let pick = self.random.borrow_mut().random_uint32_uniform(n);
        let Some(entry) = self.zoos.borrow().get(pick as usize).cloned() else { return };
        let Some(zoo) = entry else { return };
        let manager_ptr = std::ptr::from_ref::<Self>(self) as usize as u64;
        self.ms2
            .borrow()
            .clone()
            .expect("cSC4ParkManager+0x68 (spMS2) null (the original crashes)")
            .post(&msg::ZooEscape { manager_ptr, zoo: Some(zoo.clone()) }, false);
        let city = ctx().city();
        let Some(acm) = city.get_automata_controller_manager() else { return };
        acm.add_controllers_from_occupant_group_by_name(&EngineString::from_str(ZOO_ESCAPE_AUTOMATA), Some(&zoo), None);
    }

    /// Does nothing without parks. If the department's funding is at or below the threshold and the low-funding flag is clear, sets the flag and sets each park's lot to condition 2. If funding is above the threshold and the flag is set, clears it and sets each lot to condition 0. A NaN funding changes nothing.
    /// Then, if there are zoos, the escape chance is the curve evaluated at funding × 100, times 0.01. A uniform random draw below that chance starts `begin_zoo_escape`.
    pub fn do_monthly_simulation(&self) {
        if self.parks.borrow().is_empty() {
            return;
        }
        let dept =
            self.department.borrow().clone().expect("cSC4ParkManager+0x70 (department) null (the original crashes)");
        let funding = dept.get_funding_percentage().0;
        let threshold = self.threshold.get();
        let underfunded = self.underfunded.get();
        let condition = if !(threshold >= funding) || underfunded {
            if funding > threshold && underfunded {
                self.underfunded.set(false);
                Some(PARK_CONDITION_NORMAL)
            } else {
                None
            }
        } else {
            self.underfunded.set(true);
            Some(PARK_CONDITION_UNDERFUNDED)
        };
        if let Some(c) = condition {
            let parks = self.parks.borrow().clone();
            for p in &parks {
                if let Some(lot) = self.get_lot_where_occupant_resides(p.as_ref()) {
                    lot.set_condition(Lot_BuildingCondition(c));
                }
            }
        }
        if self.zoos.borrow().is_empty() {
            return;
        }
        let out = curve_output(&self.curve.borrow(), funding * 100.0f32);
        let chance = f64::from(out * 0.01f32);
        let r = self.random.borrow_mut().random_double_uniform();
        if chance > r {
            self.begin_zoo_escape();
        }
    }

    /// Adds a group 0x1006 building to the parks list. If it has a budget item for purpose 0xca639989 and is a building occupant, a zero line id is set to the building type and written into the budget item. If the id is still zero, it stops there.
    /// Otherwise it looks up the department's line item for that id, or creates one for the building type with its display flag set. It adds the building's cost to full expenses and increments the secondary count by one.
    /// Finally, a group 0x1702 building is added to the zoos.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() == OCCUPANT_TYPE_BUILDING && occ.is_occupant_group(OCCUPANT_GROUP_PARK) {
            self.parks.borrow_mut().push(Some(occ.clone()));
            let budget = self.budget();
            let mut item = empty_budget_item();
            if budget.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), BUDGET_PURPOSE_PARK, &mut item)
                && let Some(bo) = occ.as_building_occupant()
            {
                let dept = budget
                    .get_department_budget(item.department_id)
                    .expect("GetDepartmentBudget null (the original crashes)");
                let mut has_line = true;
                if item.line_item_id == 0 {
                    item.line_item_id = bo.get_building_type().cast_unsigned();
                    budget.change_budget_item_line(
                        occ.as_property_holder().as_ref(),
                        item.index.cast_signed(),
                        item.line_item_id,
                    );
                    has_line = item.line_item_id != 0;
                }
                if has_line {
                    let li = if let Some(li) = dept.get_line_item(item.line_item_id) {
                        li
                    } else {
                        let li = dept
                                .create_line_item_for_building_type(item.line_item_id, false)
                                .expect("CreateLineItemForBuildingType null (the original calls SetDisplayFlag before its null check)");
                        li.set_display_flag(2, true);
                        li
                    };
                    li.add_to_full_expenses(item.cost);
                    li.set_secondary_info_field(li.get_secondary_info_field().wrapping_add(1));
                }
                // The release of `bo` is the Rc's drop.
            }
        }
        if occ.get_type() == OCCUPANT_TYPE_BUILDING && occ.is_occupant_group(OCCUPANT_GROUP_ZOO) {
            self.zoos.borrow_mut().push(Some(occ.clone()));
        }
    }

    /// Removes a group 0x1006 building from the parks, removing every matching entry. With its budget item, the matching line item has the building's cost subtracted from full expenses and its secondary count decremented by one.
    /// A group 0x1702 building is removed from the zoos in the same way.
    /// Each removed entry is simply dropped, decrementing its reference count, even if several matched.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() == OCCUPANT_TYPE_BUILDING && occ.is_occupant_group(OCCUPANT_GROUP_PARK) {
            remove_all(&mut self.parks.borrow_mut(), occ);
            let budget = self.budget();
            let mut item = empty_budget_item();
            if budget.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), BUDGET_PURPOSE_PARK, &mut item)
                && let Some(li) = budget.get_line_item_from_budget_item(&mut item)
            {
                li.add_to_full_expenses(item.cost.wrapping_neg());
                li.set_secondary_info_field(li.get_secondary_info_field().wrapping_sub(1));
            }
        }
        if occ.get_type() == OCCUPANT_TYPE_BUILDING && occ.is_occupant_group(OCCUPANT_GROUP_ZOO) {
            remove_all(&mut self.zoos.borrow_mut(), occ);
        }
    }

    /// Message 0x66956816 runs `do_monthly_simulation`. Inserted or removed occupants whose property holder lacks property 0x29244db are passed to `do_occupant_inserted` or `do_occupant_removed`. Always returns true.
    pub fn do_message_impl(&self, msg: &dyn Msg2) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::GraphsView(_) => {
                self.do_monthly_simulation();
                true
            }
            msg::OccupantRemoved(_) | msg::OccupantInserted(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original crashes)");
                let ph = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                if ph.has_property(PROP_IGNORED_OCCUPANT) {
                    return true;
                }
                if t == MSG_OCCUPANT_REMOVED {
                    self.do_occupant_removed(&occ);
                } else {
                    self.do_occupant_inserted(&occ);
                }
                true
            }
            _ => true,
        })
    }
}

// On drop, the curve's vector is freed and both lists are cleared without releasing their entries.

impl Object for ParkManager {
    // Query interface checks interface IDs in order. `add_ref` increments the count. `release` decrements the count and returns it if it was at least 2. Otherwise it runs shutdown, frees the object and returns 0.
    framework::interfaces! { ParkManager [ref_count => ParkManager::shutdown_impl] {
        dyn ParkManagerInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl ParkManagerInterface for ParkManager {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
}

impl Serializable for ParkManager {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        /// Class ID: 0xaa3fe6bc.
        return PARK_MANAGER_CLSID
    }
}

impl framework::message2::MessageTarget2Interface for ParkManager {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

#[cfg(test)]
mod tests_parks;
