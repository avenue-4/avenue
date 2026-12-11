//! Civic building simulator. Holds the civic department budget, the set of excluded buildings, the map of conditional building statuses, the list of occupants of group 0x1917, and the list of landmarks with budget (purpose 0xaa59670c; its size is `GetLandmarkCount`).
//! The lists hold `Rc`s: inserting clones the handle (taking a reference), and shutdown or building removal releases it. Dropping the struct releases the references the lists hold.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;
use framework::libcxx::{UnorderedMap, UnorderedSet};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

/// Class id of the simulator.
pub const CLSID_CIVIC_BUILDING_SIMULATOR: u32 = 0x0a41_3481;
/// Returns the message-target-2 interface for this object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Department created by Init for the civic budget: its id and group.
pub const DEPT_CIVIC: u32 = 0x8a41_6368;
pub const DEPT_CIVIC_GROUP: u32 = 0x6a35_7b96;
/// Departments used for landmarks and rewards: their ids and groups.
pub const DEPT_LANDMARK: u32 = 0xea59_717a;
pub const DEPT_LANDMARK_GROUP: u32 = 0xea59_7195;
pub const DEPT_REWARD: u32 = 0x2a5a_723f;
pub const DEPT_REWARD_GROUP: u32 = 0x0a5a_72d1;
/// SetDepartmentName(text group, instance) for the three (Init).
pub const DEPT_NAME_GROUP: u32 = 0x6a3f_f01c;
pub const DEPT_CIVIC_NAME: u32 = 0xca49_1dd2;
pub const DEPT_LANDMARK_NAME: u32 = 0x4a59_726d;
pub const DEPT_REWARD_NAME: u32 = 0x8a5a_7330;

/// Budget item purposes used on lot activation, building removal and the monthly simulation.
pub const PURPOSE_LANDMARK: u32 = 0xaa59_670c;
pub const PURPOSE_INCOME: u32 = 0x4a5a_495e;
/// Occupant group of the buildings that can start the ape escape event.
pub const OCCUPANT_GROUP_APE_ESCAPE: u32 = 0x1917;
/// Occupant type reported for buildings in `DoMessage`.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Building properties read on insert and removal: the "conditional" flag and the exclusion id.
pub const PROP_CONDITIONAL: u32 = 0xea32_09f8;
pub const PROP_EXCLUSION_ID: u32 = 0xea2e_078b;

/// Messages: Init registers the three on spMS2; the monthly one comes from `AddAgent` of spSimulator.
pub const MSG_LOT_STATE: u32 = <msg::LotStateChanged as MessageId>::ID;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_MONTHLY: u32 = <msg::GraphsView as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::LotStateChanged, msg::OccupantInserted, msg::OccupantRemoved];

/// One hundred percent.
const PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);
/// Probability used in the monthly simulation: the f32 value 0.01 widened to f64.
const APE_ESCAPE_CHANCE: f64 = 0.009999999776482582;

pub type OccupantList = Vec<Option<Rc<dyn OccupantInterface>>>;
type Status = CivicBuildingSimulator_ConditionalBuildingStatus;

fn new_status() -> Status {
    Status { category: 0, _pad1: 0, value_u16_2: 0, _pad2: 0, name: EngineString::new() }
}

fn copy_status(s: &Status) -> Status {
    let mut name = EngineString::new();
    name.copy_from(&s.name);
    Status { category: s.category, _pad1: s._pad1, value_u16_2: s.value_u16_2, _pad2: s._pad2, name }
}

thread_local! {}

/// Looks up the game data registry through the framework's system service lookup. Returns None without the service, so callers get a null registry for AddNode/AddValue.
fn game_data_registry() -> Option<Rc<dyn GameDataRegistryInterface>> {
    ctx().try_game_data_registry()
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Reads a bool property by id from the holder; returns false when there is no property.
fn prop_bool(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut bool) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_bool(out) != 0,
        None => false,
    }
}

/// Reads a u32 property by id from the holder; None when there is no property.
fn prop_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<u32> {
    let h = h?;
    let p = h.get_property(id)?;
    let mut out = 0u32;
    if p.get_property_value().get_val_uint32(&mut out) & 0xff != 0 { Some(out) } else { None }
}

fn same_occupant(entry: Option<&Rc<dyn OccupantInterface>>, occ: &Rc<dyn OccupantInterface>) -> bool {
    entry.is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(occ)))
}

/// Whether a building other than `removed` that carries exclusion id `id` still stands in the city.
/// The city itself is the reference count, so it stays correct across save and load without
/// storing anything extra.
fn exclusion_held_elsewhere(id: u32, removed: &Rc<dyn OccupantInterface>) -> bool {
    let Some(manager) = ctx().try_occupant_manager() else { return false };
    let mut standing = Vec::new();
    manager.get_occupants_by_standard_city_cells_filter(
        &mut standing,
        Some(&[0, 0]),
        Some(&[i32::MAX, i32::MAX]),
        None,
        u32::MAX,
    );
    standing.iter().any(|o| {
        !same_occupant(Some(o), removed)
            && o.get_type() == OCCUPANT_TYPE_BUILDING
            && prop_u32(o.as_property_holder().as_ref(), PROP_EXCLUSION_ID) == Some(id)
    })
}

/// Wraps an i32 in a variant (sint32 type 7) via av_lib's `from_sint32`.
fn variant_sint32(v: i32) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_sint32(v).into_rc()
}

pub struct CivicBuildingSimulator {
    /// Self handle: `target`, `unknown` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// Whether Init has already run.
    initialized: Cell<bool>,
    /// The civic department budget (`DEPT_CIVIC`), read from and written to the save.
    department: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// Excluded building ids (property 0xea2e078b). An id stays while any building carrying it stands.
    excluded: RefCell<UnorderedSet<u32>>,
    /// State of the conditional buildings, per instance.
    conditional: RefCell<UnorderedMap<u32, Status>>,
    /// Occupants of group 0x1917, the candidates for the ape escape event.
    ape_escape: RefCell<OccupantList>,
    /// Landmarks with a budget item (the size is the landmark count).
    landmarks: RefCell<OccupantList>,
    /// Buildings whose monthly income has been added to the budget, so that activating the same lot again adds it once.
    income_charged: RefCell<OccupantList>,
}

framework::concrete_slot!(CivicBuildingSimulator);

impl CivicBuildingSimulator {
    // Everything starts zeroed, with empty tables.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|w| Self {
            me: w.clone(),
            initialized: Cell::new(false),
            department: RefCell::new(None),
            excluded: RefCell::new(UnorderedSet::new()),
            conditional: RefCell::new(UnorderedMap::new()),
            ape_escape: RefCell::new(Vec::new()),
            landmarks: RefCell::new(Vec::new()),
            income_charged: RefCell::new(Vec::new()),
        });
        Self::publish_concrete(&rc);
        rc
    }

    /// Every conditional (reward) building with the first byte of its status, by building id: the
    /// test kernel's city dump.
    pub fn conditional_states(&self) -> Vec<(u32, u8)> {
        let mut v: Vec<(u32, u8)> = self.conditional.borrow().iter().map(|(k, s)| (*k, s.category)).collect();
        v.sort_unstable();
        v
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4CivicBuildingSimulator outside an Rc") as TargetRef
    }

    fn unknown(&self) -> Rc<dyn Object> {
        self.me.upgrade().expect("cSC4CivicBuildingSimulator outside an Rc") as Rc<dyn Object>
    }

    /// Occupants of group 0x1917 (`ape_escape`), in list order.
    pub fn ape_escape_occupants(&self) -> OccupantList {
        self.ape_escape.borrow().clone()
    }

    /// Landmarks with a budget item (`landmarks`), in list order.
    pub fn landmark_occupants(&self) -> OccupantList {
        self.landmarks.borrow().clone()
    }

    /// Command handler for the landmark count. Resolves the simulator from the context of the entry for `key`; a null simulator gives 0, otherwise `GetLandmarkCount`. Sets output parameter 1 to the count as a variant and returns true.
    pub fn s_get_landmark_count(
        key: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        let entry = reg.get_entry_id_value(key);
        let ctx = reg.get_entry_context(entry);
        let count = if ctx.is_null() {
            0
        } else {
            // SAFETY: the context is the `this` that Init passed to AddValue; Shutdown removes the
            // entry
            // before the simulator is dropped.
            let sim = unsafe { &*(ctx as *const CivicBuildingSimulator) };
            sim.get_landmark_count_impl()
        };
        let v = variant_sint32(count);
        output.expect("cIGZCommandParameterSet null (the original does not test)").set_parameter(1, &*v);
        true
    }

    fn init_impl(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        let budget = av_iface::prelude::ctx().budget_sim();
        if self.department.borrow().is_none() {
            let d = budget.create_department_budget(DEPT_CIVIC, DEPT_CIVIC_GROUP);
            *self.department.borrow_mut() = d.clone();
            // Creates the department without testing for null: a null result from CreateDepartmentBudget panics here.
            let d = d.expect("CreateDepartmentBudget null (the original does not test)");
            d.set_department_name(DEPT_NAME_GROUP, DEPT_CIVIC_NAME);
            d.set_max_allowed_funding_percentage(&PERCENTAGE_ONE_HUNDRED);
        }
        for (id, group, name) in [
            (DEPT_LANDMARK, DEPT_LANDMARK_GROUP, DEPT_LANDMARK_NAME),
            (DEPT_REWARD, DEPT_REWARD_GROUP, DEPT_REWARD_NAME),
        ] {
            if budget.get_department_budget(id).is_none()
                && let Some(d) = budget.create_department_budget(id, group)
            {
                d.set_department_name(DEPT_NAME_GROUP, name);
                d.set_max_allowed_funding_percentage(&PERCENTAGE_ONE_HUNDRED);
            }
        }
        let ms2 = ms2().expect("SL::spMS2 null (the original does not test)");
        let t = self.target();
        SUBSCRIPTIONS.add(&*ms2, &t);
        let sim = av_iface::prelude::ctx().simulator();
        sim.add_agent(Some(&t), 6, &EngineString::from_str("cSC4CivicBuildingSimulator"), 2);
        let me = self.unknown();
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_node_c_civic_building_simulator(
            Some(&me),
            "civic",
            None,
            0,
            std::ptr::null_mut(),
            reg.as_ref(),
        );
        let reg = game_data_registry();
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        ::av_effects::ns_game_data_registry::add_value_c_civic_building_simulator(
            Self::s_get_landmark_count as *mut c_void,
            "get_landmark_count",
            Self::s_get_landmark_count,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        true
    }

    fn shutdown_impl(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        if let Some(reg) = game_data_registry() {
            // Look up this object's own interface, remove its child entry from the registry, then
            // release it.
            let me = self.unknown();
            reg.remove_child_entry(Some(&me));
        }
        // Release each occupant and clear `ape_escape`, then `landmarks` (dropping the Rc releases
        // it).
        let old = std::mem::take(&mut *self.ape_escape.borrow_mut());
        drop(old);
        let old = std::mem::take(&mut *self.landmarks.borrow_mut());
        drop(old);
        self.income_charged.borrow_mut().clear();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        let d = self.department.borrow_mut().take();
        drop(d);
        if let Some(ms2) = ms2() {
            let t = self.target();
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        self.initialized.set(false);
        true
    }

    /// Writes version 6 as a u16, then the set (size and ids in node order), then the map (size; for each entry the key, a u8, a u16 and the value's string), then the department via its serializable write, then the two lists. Returns false if the stream has an error.
    fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(6);
        {
            let set = self.excluded.borrow();
            s.set_uint32(set.len().trunc::<u32>());
            for id in set.iter() {
                s.set_uint32(*id);
            }
        }
        {
            let map = self.conditional.borrow();
            s.set_uint32(map.len().trunc::<u32>());
            for (k, v) in map.iter() {
                s.set_uint32(*k);
                s.set_uint8(v.category);
                s.set_uint16(v.value_u16_2);
                s.set_gz_str(&v.name);
            }
        }
        let d = self.department.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, d.as_ref());
        ::av_lib::load_save_help::write_occupant_list(s, &self.ape_escape.borrow());
        ::av_lib::load_save_help::write_occupant_list(s, &self.landmarks.borrow());
        !s.get_error()
    }

    /// Returns false if the version is not 6. The ids are inserted into the set without clearing it. The map values are written by entry access, copying the u32 and the string. The department is released and read again using the department interface id, without taking a reference. Then the two lists are read; returns false if the stream has an error.
    /// Counts start at 0, so a failed read of a count leaves it at zero. An entry the record cannot supply, or a list that fails, ends the read with false.
    fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 6 {
            return false;
        }
        let mut count = 0u32;
        s.get_uint32(&mut count);
        while count != 0 {
            count -= 1;
            let mut id = 0u32;
            s.get_uint32(&mut id);
            if s.get_error() {
                return false;
            }
            self.excluded.borrow_mut().insert(id);
        }
        let mut count = 0u32;
        s.get_uint32(&mut count);
        while count != 0 {
            count -= 1;
            let mut key = 0u32;
            let mut f0 = 0u8;
            let mut f2 = 0u16;
            let mut name = EngineString::new();
            s.get_uint32(&mut key);
            s.get_uint8(&mut f0);
            s.get_uint16(&mut f2);
            s.get_gz_str(&mut name);
            if s.get_error() {
                return false;
            }
            let mut map = self.conditional.borrow_mut();
            let v = map.get_or_insert_with(key, new_status);
            v.category = f0;
            v._pad1 = 0;
            v.value_u16_2 = f2;
            v.name.copy_from(&name);
        }
        let old = self.department.borrow_mut().take();
        drop(old);
        let d: Option<Rc<dyn DepartmentBudgetInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.department.borrow_mut() = d;
        let mut l = OccupantList::new();
        if !::av_lib::load_save_help::read_occupant_list(s, &mut l) {
            return false;
        }
        *self.ape_escape.borrow_mut() = l;
        let mut l = OccupantList::new();
        if !::av_lib::load_save_help::read_occupant_list(s, &mut l) {
            return false;
        }
        *self.landmarks.borrow_mut() = l;
        !s.get_error()
    }

    pub fn do_lot_activated(&self, lot: &dyn LotInterface) {
        let Some(building) = lot.get_building() else { return };
        let ph = building.as_occupant().as_property_holder();
        let budget = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem::default();
        // A lot can activate again; a landmark already listed has had its upkeep charged.
        if budget.get_budget_item_for_purpose(ph.as_ref(), PURPOSE_LANDMARK, &mut item)
            && !self.landmarks.borrow().iter().any(|o| same_occupant(o.as_ref(), &building.as_occupant()))
        {
            if item.line_item_id == 0 {
                let t = building.get_building_type();
                item.line_item_id = t.cast_unsigned();
                budget.change_budget_item_line(ph.as_ref(), item.index.cast_signed(), t.cast_unsigned());
            }
            if let Some(dept) = budget.get_department_budget(item.department_id) {
                match dept.get_line_item(item.line_item_id) {
                    Some(li) => li.add_to_full_expenses(item.cost),
                    None => {
                        if let Some(li) = dept.create_line_item_for_building_type(item.line_item_id, false) {
                            li.add_to_full_expenses(item.cost);
                        }
                    }
                }
            }
            // Take a reference to the building and push it as an occupant onto `landmarks`.
            self.landmarks.borrow_mut().push(Some(building.as_occupant()));
        }
        // A lot can activate again; a building already listed has had its income added.
        if budget.get_budget_item_for_purpose(ph.as_ref(), PURPOSE_INCOME, &mut item)
            && !self.income_charged.borrow().iter().any(|o| same_occupant(o.as_ref(), &building.as_occupant()))
            && let Some(dept) = budget.get_department_budget(item.department_id)
        {
            self.income_charged.borrow_mut().push(Some(building.as_occupant()));
            let t = building.get_building_type().cast_unsigned();
            if let Some(li) = dept.get_line_item(t) {
                li.add_to_income(item.cost);
            } else {
                // Sets the type to 1 before testing the result for null.
                let li = dept.create_line_item_for_building_type(t, false);
                let li = li.expect("CreateLineItemForBuildingType null (the original does not test)");
                li.set_type(LineItem_LineItemType(1));
                li.add_to_income(item.cost);
            }
        }
        if !building.as_occupant().is_occupant_group(OCCUPANT_GROUP_APE_ESCAPE) {
            return;
        }
        let occ = building.as_occupant();
        let present = self.ape_escape.borrow().iter().any(|o| same_occupant(o.as_ref(), &occ));
        if present {
            return;
        }
        // Push the building as an occupant onto `ape_escape`, and take a reference to the building.
        self.ape_escape.borrow_mut().push(Some(building.as_occupant()));
    }

    pub fn do_monthly_simulation(&self) {
        let n = self.ape_escape.borrow().len();
        if n != 0 {
            let mut rng = Random::new(u32::MAX); // Random(-1)
            let x = rng.random_double_uniform();
            if x <= APE_ESCAPE_CHANCE {
                let k = rng.random_uint32_uniform(n.trunc::<u32>()) as usize;
                // Advance k nodes from the first, stopping at the end.
                let picked = self.ape_escape.borrow().get(k).cloned();
                if let Some(occ) = picked {
                    let city = ctx().city();
                    if let Some(mgr) = city.get_automata_controller_manager() {
                        mgr.add_controllers_from_occupant_group_by_name(
                            &EngineString::from_str("ape_escape"),
                            occ.as_ref(),
                            None,
                        );
                    }
                }
            }
        }
        // A saved landmark whose content is no longer installed loads as an empty entry: drop it.
        self.landmarks.borrow_mut().retain(Option::is_some);
        if self.landmarks.borrow().is_empty() {
            return;
        }
        let budget = ctx().budget_sim();
        let list = self.landmarks.borrow().clone();
        for occ in list.into_iter().flatten() {
            let mut item = BudgetSimulator_BudgetItem::default();
            let ph = occ.as_property_holder();
            if !budget.get_budget_item_for_purpose(ph.as_ref(), PURPOSE_LANDMARK, &mut item) {
                continue;
            }
            let Some(dept) = budget.get_department_budget(item.department_id) else { continue };
            let lm = ctx().lot_manager();
            let Some(lot) = lm.get_occupant_lot(Some(&occ)) else { continue };
            let funding = dept.get_funding_percentage().0;
            let cond = lot.get_condition();
            // Funding below 0.5 takes this branch; NaN fails the comparison and takes the else branch.
            if funding < 0.5f32 {
                if cond.0 == 0 {
                    lot.set_condition(Lot_BuildingCondition(2));
                }
            } else if cond.0 == 2 {
                lot.set_condition(Lot_BuildingCondition(0));
            }
        }
    }

    pub fn do_building_removed(&self, b: &dyn BuildingOccupantInterface) {
        let ph = b.as_occupant().as_property_holder();
        let budget = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem::default();
        if budget.get_budget_item_for_purpose(ph.as_ref(), PURPOSE_LANDMARK, &mut item) {
            budget.remove_budget_item_from_budget(ph.as_ref(), item.index.cast_signed());
            let occ = b.as_occupant();
            // Every entry for this building goes, including repeats a save may already hold.
            self.landmarks.borrow_mut().retain(|o| !same_occupant(o.as_ref(), &occ));
        }
        {
            let occ = b.as_occupant();
            self.income_charged.borrow_mut().retain(|o| !same_occupant(o.as_ref(), &occ));
        }
        if budget.get_budget_item_for_purpose(ph.as_ref(), PURPOSE_INCOME, &mut item)
            && let Some(dept) = budget.get_department_budget(item.department_id)
        {
            let t = b.get_building_type().cast_unsigned();
            if let Some(li) = dept.get_line_item(t) {
                li.set_income(li.get_income().wrapping_sub(item.cost));
                if li.get_income() <= 0 {
                    dept.remove_line_item(t);
                }
            }
        }
        if !b.as_occupant().is_occupant_group(OCCUPANT_GROUP_APE_ESCAPE) {
            return;
        }
        let occ = b.as_occupant();
        let mut l = self.ape_escape.borrow_mut();
        if let Some(i) = l.iter().position(|o| same_occupant(o.as_ref(), &occ)) {
            // Remove the entry and release the building.
            let removed = l.remove(i);
            drop(l);
            drop(removed);
        }
    }

    fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        if t.wrapping_sub(MSG_OCCUPANT_INSERTED) >= 2 {
            if t != MSG_LOT_STATE {
                if t == MSG_MONTHLY {
                    self.do_monthly_simulation();
                }
                return true;
            }
            assert!(msg.get_unknown().is_some(), "GetIGZUnknown null (the original does not test)");
            let Some(lot) = framework::message2::take_unknown::<dyn LotInterface>(&**msg) else { return true };
            if msg.get_data(2).trunc::<u32>() == 3 {
                self.do_lot_activated(&*lot);
            }
            return true;
        }
        let occ = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
            .expect("GetVoid1 null or without cISC4Occupant (the original does not test it)");
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        let ph = occ.as_property_holder();
        let mut conditional = false;
        prop_bool(ph.as_ref(), PROP_CONDITIONAL, &mut conditional);
        if conditional {
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            if let Some(bo) = occ.as_building_occupant() {
                let bds = ctx().building_development_sim();
                if bds.get_building_key_from_type(bo.get_building_type().cast_unsigned(), &mut key) {
                    // Get the conditional building status for this class, then add 1 or -1 to `f2`.
                    let mut map = self.conditional.borrow_mut();
                    if let Some((_, st)) = map.iter_mut().find(|(k, _)| **k == key.instance_id) {
                        st.value_u16_2 = if t == MSG_OCCUPANT_INSERTED {
                            st.value_u16_2.saturating_add(1)
                        } else {
                            st.value_u16_2.saturating_sub(1)
                        };
                    }
                }
            }
        }
        match prop_u32(ph.as_ref(), PROP_EXCLUSION_ID) {
            None if t != MSG_OCCUPANT_REMOVED => return true,
            None => {}
            Some(id) if t == MSG_OCCUPANT_INSERTED => {
                self.excluded.borrow_mut().insert(id);
                return true;
            }
            Some(id) => {
                if !exclusion_held_elsewhere(id, &occ) {
                    self.excluded.borrow_mut().remove(&id);
                }
            }
        }
        let Some(bo) = occ.as_building_occupant() else {
            return true;
        };
        self.do_building_removed(&*bo);
        true
    }

    /// Returns the number of entries in the landmark list.
    fn get_landmark_count_impl(&self) -> i32 {
        self.landmarks.borrow().len().trunc::<i32>()
    }
}

impl Drop for CivicBuildingSimulator {
    /// Dropping the simulator clears the landmark and occupant lists, drops the map and set, and releases the civic department.
    /// Dropping the lists' `Rc`s is what releases their references.
    fn drop(&mut self) {
        self.landmarks.get_mut().clear();
        self.ape_escape.get_mut().clear();
        self.conditional.get_mut().clear();
        self.excluded.get_mut().clear();
        self.department.get_mut().take();
    }
}

impl Object for CivicBuildingSimulator {
    // Interfaces are matched in order. AddRef increments the reference count and Release decrements it, with no action on the last release; freeing happens when the `Rc` is dropped. The count is not behaviour here, so the trait defaults apply.
    framework::interfaces! { CivicBuildingSimulator {
        dyn CivicBuildingSimulatorInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl Serializable for CivicBuildingSimulator {
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_impl(stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_impl(stream)
    }
    framework::gzclsid! {
        return CLSID_CIVIC_BUILDING_SIMULATOR
    }
}

impl framework::message2::MessageTarget2Interface for CivicBuildingSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl CivicBuildingSimulatorInterface for CivicBuildingSimulator {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Checks whether the building id is in the excluded set.
    fn is_building_excluded(&self, building_id: u32) -> bool {
        self.excluded.borrow().contains(&building_id)
    }
    /// Returns a copy of the status stored for this id, or None if there is none.
    fn get_conditional_building_status(&self, building_id: u32) -> Option<Status> {
        self.conditional.borrow().get(&building_id).map(copy_status)
    }
    /// Stores a copy of the status under this id, inserting the entry if absent. Copies the u32 field and the string.
    fn update_conditional_building_status(&self, building_id: u32, status: &Status) {
        let mut map = self.conditional.borrow_mut();
        let v = map.get_or_insert_with(building_id, new_status);
        v.category = status.category;
        v._pad1 = status._pad1;
        v.value_u16_2 = status.value_u16_2;
        v.name.copy_from(&status.name);
    }
    /// Returns the landmark count.
    fn get_landmark_count(&self) -> i32 {
        self.get_landmark_count_impl()
    }
}

#[cfg(test)]
mod tests_lifecycle;
#[cfg(test)]
mod tests_state;
