//! Tests for how the simulator follows buildings through a city's life: activation, the monthly
//! tick, removal, and reload.
use super::*;
use av_testkit::{FakeOccupantManager, FakePropertyHolder, FakeValue, Msg, World};

const BUILDING_TYPE: i32 = 0x500;
const LINE_COST: i64 = 250;

struct Building {
    me: Weak<Building>,
    holder: Rc<FakePropertyHolder>,
}

impl Building {
    fn new() -> Rc<Building> {
        let b = Rc::new_cyclic(|me| Building { me: me.clone(), holder: Rc::new(FakePropertyHolder::default()) });
        framework::concrete_slot::publish_role(&b.occupant());
        b
    }
    fn occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me.upgrade().expect("alive")
    }
}

impl Object for Building {
    framework::interfaces! { Building { dyn OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Building {
    fn get_type(&self) -> u32 {
        OCCUPANT_TYPE_BUILDING
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        Some(self.me.upgrade()?)
    }
    fn is_occupant_group(&self, _group: u32) -> bool {
        false
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: 1, y1: 1, x2: 1, y2: 1 };
    }
}

impl FakeBuildingOccupantInterface for Building {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.occupant()
    }
    fn get_building_type(&self) -> i32 {
        BUILDING_TYPE
    }
}

#[derive(Default)]
struct Line {
    expenses: Cell<i64>,
    income: Cell<i64>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn add_to_full_expenses(&self, value: i64) {
        self.expenses.set(self.expenses.get() + value);
    }
    fn add_to_income(&self, value: i64) {
        self.income.set(self.income.get() + value);
    }
    fn get_income(&self) -> i64 {
        self.income.get()
    }
    fn set_income(&self, income: i64) {
        self.income.set(income);
    }
}

#[derive(Default)]
struct Department {
    line: Rc<Line>,
    removed_lines: Cell<u32>,
}
impl Object for Department {}
impl FakeDepartmentBudgetInterface for Department {
    fn get_line_item(&self, _id: u32) -> Option<Rc<dyn LineItemInterface>> {
        Some(self.line.clone())
    }
    fn remove_line_item(&self, _value: u32) {
        self.removed_lines.set(self.removed_lines.get() + 1);
    }
}

/// A budget in which every building has a landmark item and no income item (or the reverse with `income_items`).
#[derive(Default)]
struct Budget {
    department: Rc<Department>,
    removed_items: Cell<u32>,
    /// Gives every building an income item instead of a landmark item.
    income_items: bool,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_budget_item_for_purpose(
        &self,
        _holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        out.line_item_id = 1;
        out.cost = LINE_COST;
        purpose == if self.income_items { PURPOSE_INCOME } else { PURPOSE_LANDMARK }
    }
    fn get_department_budget(&self, _id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        Some(self.department.clone())
    }
    fn remove_budget_item_from_budget(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>, _index: i32) {
        self.removed_items.set(self.removed_items.get() + 1);
    }
}

struct Lot(Rc<Building>);
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        Some(self.0.clone())
    }
}

/// A lot manager that knows no lot, so the monthly tick stops after the lookup.
#[derive(Default)]
struct Lots {
    asked: Cell<u32>,
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_occupant_lot(&self, _occupant: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        self.asked.set(self.asked.get() + 1);
        None
    }
}

struct DevelopmentSim;
impl Object for DevelopmentSim {}
impl FakeBuildingDevelopmentSimulatorInterface for DevelopmentSim {
    fn get_building_key_from_type(&self, value: u32, out: &mut PersistResourceKey) -> bool {
        out.instance_id = value;
        true
    }
}

fn deliver(t: &CivicBuildingSimulator, id: u32, building: &Rc<Building>) {
    let object: Rc<dyn Object> = building.clone();
    assert!(t.do_message_impl(&Msg::new().unknown(object).message(id)));
}

/// An empty landmark entry (content that is no longer installed) is dropped by the monthly tick,
/// and the landmarks around it are still processed.
#[test]
fn monthly_tick_drops_missing_landmarks() {
    let lots = Rc::new(Lots::default());
    let _w = World::builder().budget_sim(Rc::new(Budget::default())).lot_manager(lots.clone()).build();
    let t = CivicBuildingSimulator::new();
    let b = Building::new();
    t.landmarks.borrow_mut().extend([None, Some(b.occupant()), None]);
    t.do_monthly_simulation();
    assert_eq!(t.get_landmark_count(), 1);
    assert_eq!(lots.asked.get(), 1);
}

/// A second activation of the same landmark lot charges no second upkeep, and one removal clears it.
#[test]
fn double_activation_counts_a_landmark_once() {
    let budget = Rc::new(Budget::default());
    let _w = World::builder().budget_sim(budget.clone()).build();
    let t = CivicBuildingSimulator::new();
    let b = Building::new();
    t.do_lot_activated(&Lot(b.clone()));
    t.do_lot_activated(&Lot(b.clone()));
    assert_eq!(t.get_landmark_count(), 1);
    assert_eq!(budget.department.line.expenses.get(), LINE_COST);
    t.do_building_removed(&*b);
    assert_eq!(t.get_landmark_count(), 0);
    assert_eq!(budget.removed_items.get(), 1);
}

/// A second activation of the same income lot adds its monthly income once; removing the building takes it back and drops the line.
#[test]
fn double_activation_adds_income_once() {
    let budget = Rc::new(Budget { income_items: true, ..Budget::default() });
    let _w = World::builder().budget_sim(budget.clone()).build();
    let t = CivicBuildingSimulator::new();
    let b = Building::new();
    t.do_lot_activated(&Lot(b.clone()));
    t.do_lot_activated(&Lot(b.clone()));
    assert_eq!(budget.department.line.income.get(), LINE_COST);
    t.do_building_removed(&*b);
    assert_eq!(budget.department.line.income.get(), 0);
    assert_eq!(budget.department.removed_lines.get(), 1);
    // After removal the same building may be added again.
    t.do_lot_activated(&Lot(b.clone()));
    assert_eq!(budget.department.line.income.get(), LINE_COST);
}

/// A save that already lists a landmark twice is fully cleared by removing the building.
#[test]
fn removal_clears_repeated_landmark_entries() {
    let _w = World::builder().budget_sim(Rc::new(Budget::default())).build();
    let t = CivicBuildingSimulator::new();
    let b = Building::new();
    t.landmarks.borrow_mut().extend([Some(b.occupant()), Some(b.occupant())]);
    t.do_building_removed(&*b);
    assert_eq!(t.get_landmark_count(), 0);
}

/// Two buildings share an exclusion id: it stays until the last one is gone. The buildings are only
/// in the city, never announced to this simulator, as after loading a save.
#[test]
fn shared_exclusion_id_lasts_until_the_last_copy_is_removed() {
    const ID: u32 = 0x77;
    let city = Rc::new(FakeOccupantManager::new());
    let budget = Rc::new(Budget::default());
    let _w = World::builder().budget_sim(budget).occupant_manager(city.clone()).build();
    let t = CivicBuildingSimulator::new();
    let (a, b) = (Building::new(), Building::new());
    for x in [&a, &b] {
        x.holder.set(PROP_EXCLUSION_ID, FakeValue::Uint32(ID));
        city.seed(x.occupant());
    }
    t.excluded.borrow_mut().insert(ID);
    city.occupants.borrow_mut().remove(0);
    deliver(&t, MSG_OCCUPANT_REMOVED, &a);
    assert!(t.is_building_excluded(ID));
    city.occupants.borrow_mut().remove(0);
    deliver(&t, MSG_OCCUPANT_REMOVED, &b);
    assert!(!t.is_building_excluded(ID));
}

/// The count of a conditional building stops at zero instead of wrapping around.
#[test]
fn conditional_count_does_not_wrap_below_zero() {
    let _w = World::builder()
        .budget_sim(Rc::new(Budget::default()))
        .building_development_sim(Rc::new(DevelopmentSim))
        .build();
    let t = CivicBuildingSimulator::new();
    let b = Building::new();
    b.holder.set(PROP_CONDITIONAL, FakeValue::Bool(true));
    let id = BUILDING_TYPE.cast_unsigned();
    t.update_conditional_building_status(id, &new_status());
    deliver(&t, MSG_OCCUPANT_REMOVED, &b);
    assert_eq!(t.get_conditional_building_status(id).expect("status").value_u16_2, 0);
    deliver(&t, MSG_OCCUPANT_INSERTED, &b);
    assert_eq!(t.get_conditional_building_status(id).expect("status").value_u16_2, 1);
}
