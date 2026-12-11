//! Funding, lot condition, budget bookkeeping, zoo escape and save tests of the park manager.
use super::*;
use av_testkit::api::FakeLineItemInterface;
use av_testkit::api::{
    FakeBudgetSimulatorInterface, FakeBuildingOccupantInterface, FakeDepartmentBudgetInterface, FakeLotInterface,
    FakeLotManager, FakeOccupantInterface,
};
use av_testkit::{FakeCity, RamSegment, World};

const CELL: f32 = 16.0;

struct Line {
    expenses: Cell<i64>,
    secondary: Cell<i64>,
    display: RefCell<Vec<(u32, bool)>>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn add_to_full_expenses(&self, value: i64) {
        self.expenses.set(self.expenses.get() + value);
    }
    fn get_secondary_info_field(&self) -> i64 {
        self.secondary.get()
    }
    fn set_secondary_info_field(&self, v: i64) {
        self.secondary.set(v);
    }
    fn set_display_flag(&self, bits: u32, enabled: bool) {
        self.display.borrow_mut().push((bits, enabled));
    }
}
fn new_line() -> Rc<Line> {
    Rc::new(Line { expenses: Cell::new(0), secondary: Cell::new(0), display: RefCell::new(Vec::new()) })
}

struct Department {
    funding: Cell<f32>,
    lines: RefCell<Vec<(u32, Rc<Line>)>>,
    created: RefCell<Vec<u32>>,
}
impl Object for Department {}
impl FakeDepartmentBudgetInterface for Department {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding.get())
    }
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        let found = self.lines.borrow().iter().find(|(i, _)| *i == id).map(|(_, l)| l.clone());
        found.map(|l| l as Rc<dyn LineItemInterface>)
    }
    fn create_line_item_for_building_type(&self, id: u32, _is_local: bool) -> Option<Rc<dyn LineItemInterface>> {
        let l = new_line();
        self.lines.borrow_mut().push((id, l.clone()));
        self.created.borrow_mut().push(id);
        Some(l)
    }
}

struct Budget {
    department: Rc<Department>,
    item: RefCell<BudgetSimulator_BudgetItem>,
    has_item: Cell<bool>,
    changed: RefCell<Vec<(i32, u32)>>,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_budget_item_for_purpose(
        &self,
        _holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        if purpose != BUDGET_PURPOSE_PARK || !self.has_item.get() {
            return false;
        }
        let i = self.item.borrow();
        *out = BudgetSimulator_BudgetItem {
            department_id: i.department_id,
            line_item_id: i.line_item_id,
            purpose: i.purpose,
            _pad: 0,
            cost: i.cost,
            index: i.index,
            local_funding: i.local_funding,
        };
        true
    }
    fn get_department_budget(&self, _id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        Some(self.department.clone())
    }
    fn change_budget_item_line(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>, index: i32, line: u32) {
        self.changed.borrow_mut().push((index, line));
        self.item.borrow_mut().line_item_id = line;
    }
    fn get_line_item_from_budget_item(
        &self,
        item: &mut BudgetSimulator_BudgetItem,
    ) -> Option<Rc<dyn LineItemInterface>> {
        DepartmentBudgetInterface::get_line_item(&*self.department, item.line_item_id)
    }
}

struct Lot {
    conditions: RefCell<Vec<u32>>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn set_condition(&self, c: Lot_BuildingCondition) {
        self.conditions.borrow_mut().push(c.0);
    }
}

struct LotManager {
    lot: Option<Rc<Lot>>,
    asked: RefCell<Vec<(i32, i32, bool)>>,
}
impl Object for LotManager {}
impl FakeLotManager for LotManager {
    fn get_lot(&self, x: i32, z: i32, include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.asked.borrow_mut().push((x, z, include_hidden));
        self.lot.clone().map(|l| l as Rc<dyn LotInterface>)
    }
}

struct Building(i32);
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_type(&self) -> i32 {
        self.0
    }
}

struct Occ {
    ty: u32,
    group: u32,
    pos: [f32; 3],
    building_type: i32,
}
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn is_occupant_group(&self, g: u32) -> bool {
        g == self.group
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.pos;
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        None
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        Some(Rc::new(Building(self.building_type)))
    }
}

fn building(group: u32, cell_x: f32, cell_z: f32, building_type: i32) -> Rc<dyn OccupantInterface> {
    Rc::new(Occ {
        ty: OCCUPANT_TYPE_BUILDING,
        group,
        pos: [cell_x * CELL + 8.0, 0.0, cell_z * CELL + 8.0],
        building_type,
    })
}

struct Rig {
    world: World,
    mgr: Rc<ParkManager>,
    dept: Rc<Department>,
    budget: Rc<Budget>,
    lot: Rc<Lot>,
    lots: Rc<LotManager>,
}

fn rig_with_lot(has_lot: bool) -> Rig {
    let world = World::builder().no_resources().bus().build();
    let city = FakeCity::new().rc();
    ctx().set_city(Some(city.clone()));
    let dept = Rc::new(Department {
        funding: Cell::new(1.0),
        lines: RefCell::new(Vec::new()),
        created: RefCell::new(Vec::new()),
    });
    let item = BudgetSimulator_BudgetItem {
        department_id: PARKS_DEPARTMENT_ID,
        line_item_id: 77,
        purpose: BUDGET_PURPOSE_PARK,
        _pad: 0,
        cost: 120,
        index: 3,
        local_funding: 0.0,
    };
    let budget = Rc::new(Budget {
        department: dept.clone(),
        item: RefCell::new(item),
        has_item: Cell::new(true),
        changed: RefCell::new(Vec::new()),
    });
    let lot = Rc::new(Lot { conditions: RefCell::new(Vec::new()) });
    let lots = Rc::new(LotManager { lot: has_lot.then(|| lot.clone()), asked: RefCell::new(Vec::new()) });
    let mgr = ParkManager::new();
    *mgr.city.borrow_mut() = Some(city);
    *mgr.budget_sim.borrow_mut() = Some(budget.clone());
    *mgr.department.borrow_mut() = Some(dept.clone());
    *mgr.lot_manager.borrow_mut() = Some(lots.clone());
    *mgr.ms2.borrow_mut() = Some(world.ms2());
    Rig { world, mgr, dept, budget, lot, lots }
}

fn rig() -> Rig {
    rig_with_lot(true)
}

fn add_park(r: &Rig, x: f32, z: f32) {
    r.mgr.parks.borrow_mut().push(Some(building(OCCUPANT_GROUP_PARK, x, z, 5)));
}

/// Behaviour: a new manager has the default funding threshold of a quarter and nothing registered. Why: the constructor sets the threshold to 0.25 and leaves both lists empty.
#[test]
fn new_manager_has_the_default_threshold() {
    let m = ParkManager::new();
    assert!((m.threshold.get() - 0.25).abs() < f32::EPSILON);
    assert!(m.parks.borrow().is_empty() && m.zoos.borrow().is_empty());
    assert!(!m.underfunded.get());
    assert_eq!(m.get_gzclsid(), 0xaa3f_e6bc);
}

/// Behaviour: without parks the month does nothing at all. Why: `DoMonthlySimulation` returns first when the park list is empty, before it looks at the department.
#[test]
fn month_without_parks_does_nothing() {
    let m = ParkManager::new();
    m.do_monthly_simulation();
    assert!(!m.underfunded.get());
}

/// Behaviour: when funding falls below the threshold every park lot goes to condition 2. Why: the manager sets the lots of its parks to the underfunded condition and remembers it.
#[test]
fn low_funding_sets_every_park_lot_to_condition_two() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    add_park(&r, 4.0, 2.0);
    r.dept.funding.set(0.10);
    r.mgr.do_monthly_simulation();
    assert!(r.mgr.underfunded.get());
    assert_eq!(*r.lot.conditions.borrow(), vec![2, 2]);
}

/// Behaviour: funding exactly at the threshold counts as underfunded. Why: the check is "threshold is at least funding", so equality triggers it.
#[test]
fn funding_at_the_threshold_is_underfunded() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(0.25);
    r.mgr.do_monthly_simulation();
    assert!(r.mgr.underfunded.get());
    assert_eq!(*r.lot.conditions.borrow(), vec![2]);
}

/// Behaviour: good funding leaves the lots alone. Why: nothing is set while funding is above the threshold and the parks were not underfunded.
#[test]
fn good_funding_changes_nothing() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(0.80);
    r.mgr.do_monthly_simulation();
    assert!(!r.mgr.underfunded.get());
    assert!(r.lot.conditions.borrow().is_empty());
}

/// Behaviour: when funding recovers the lots return to condition 0 and the flag clears. Why: above the threshold with the flag set, the manager sets the lots back to normal.
#[test]
fn recovered_funding_restores_the_lots() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(0.1);
    r.mgr.do_monthly_simulation();
    r.dept.funding.set(0.5);
    r.mgr.do_monthly_simulation();
    assert!(!r.mgr.underfunded.get());
    assert_eq!(*r.lot.conditions.borrow(), vec![2, 0]);
}

/// Behaviour: staying underfunded does not touch the lots again. Why: the lots are set only when the flag changes.
#[test]
fn staying_underfunded_sets_the_lots_once() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(0.1);
    r.mgr.do_monthly_simulation();
    r.mgr.do_monthly_simulation();
    assert_eq!(*r.lot.conditions.borrow(), vec![2]);
}

/// Behaviour: a funding value that is not a number changes nothing. Why: both comparisons fail for NaN, so neither branch sets the lots.
#[test]
fn nan_funding_changes_nothing() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(f32::NAN);
    r.mgr.do_monthly_simulation();
    assert!(!r.mgr.underfunded.get());
    assert!(r.lot.conditions.borrow().is_empty());
}

/// Behaviour: a park with no lot under it is skipped. Why: `GetLotWhereOccupantResides` returns nothing and no condition is set.
#[test]
fn park_without_a_lot_is_skipped() {
    let r = rig_with_lot(false);
    add_park(&r, 1.0, 1.0);
    r.dept.funding.set(0.0);
    r.mgr.do_monthly_simulation();
    assert!(r.mgr.underfunded.get());
    assert_eq!(r.lots.asked.borrow().len(), 1);
}

/// Behaviour: the lot of a park is looked up at the cell of its position, without hidden lots. Why: the position is converted to a cell and the lot manager is asked without creating one.
#[test]
fn lot_lookup_uses_the_cell_of_the_position() {
    let r = rig();
    let occ = building(OCCUPANT_GROUP_PARK, 2.0, 6.0, 5);
    assert!(r.mgr.get_lot_where_occupant_resides(Some(&occ)).is_some());
    assert_eq!(*r.lots.asked.borrow(), vec![(2, 6, false)]);
}

fn flat_curve(r: &Rig, y: f32) {
    let pts = vec![GridPoint { x: 0.0, y }, GridPoint { x: 100.0, y }];
    r.mgr.curve.borrow_mut().set_response_curve_data(&pts);
}

fn escapes(r: &Rig) -> usize {
    r.world.sent().iter().filter(|m| m.id == MSG_ZOO_ESCAPE).count()
}

/// Behaviour: with a certain escape chance a zoo lets its animals out during the month. Why: a uniform draw below the chance (curve value times 0.01) starts the escape, which posts the escape message.
#[test]
fn certain_chance_starts_a_zoo_escape() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.mgr.zoos.borrow_mut().push(Some(building(OCCUPANT_GROUP_ZOO, 3.0, 3.0, 9)));
    flat_curve(&r, 100.0);
    r.mgr.random.borrow_mut().seed(7);
    r.mgr.do_monthly_simulation();
    assert_eq!(escapes(&r), 1);
}

/// Behaviour: with a zero chance no zoo escapes. Why: the draw is never below a chance of zero.
#[test]
fn zero_chance_never_starts_an_escape() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.mgr.zoos.borrow_mut().push(Some(building(OCCUPANT_GROUP_ZOO, 3.0, 3.0, 9)));
    flat_curve(&r, 0.0);
    for seed in 1..20 {
        r.mgr.random.borrow_mut().seed(seed);
        r.mgr.do_monthly_simulation();
    }
    assert_eq!(escapes(&r), 0);
}

/// Behaviour: no zoo, no escape, even with a certain chance. Why: the escape chance is only evaluated when the zoo list is not empty.
#[test]
fn no_zoos_means_no_escape() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    flat_curve(&r, 100.0);
    r.mgr.do_monthly_simulation();
    r.mgr.begin_zoo_escape();
    assert_eq!(escapes(&r), 0);
}

/// Behaviour: the escape chance is read at the funding in percent. Why: the curve is evaluated at funding times 100, so a ramp from 0 to 100 gives a chance equal to the funding.
#[test]
fn escape_chance_follows_the_funding_curve() {
    let r = rig();
    add_park(&r, 1.0, 1.0);
    r.mgr.zoos.borrow_mut().push(Some(building(OCCUPANT_GROUP_ZOO, 3.0, 3.0, 9)));
    let pts = vec![GridPoint { x: 0.0, y: 0.0 }, GridPoint { x: 100.0, y: 100.0 }];
    r.mgr.curve.borrow_mut().set_response_curve_data(&pts);
    r.dept.funding.set(0.0);
    for seed in 1..20 {
        r.mgr.random.borrow_mut().seed(seed);
        r.mgr.do_monthly_simulation();
    }
    assert_eq!(escapes(&r), 0, "zero funding gives a zero chance on this curve");
}

/// Behaviour: a park is added to the list and its building cost goes to a new budget line. Why: `DoOccupantInserted` creates the line for the building type, flags it for display, adds the cost and counts one more building.
#[test]
fn inserted_park_charges_a_new_budget_line() {
    let r = rig();
    r.budget.item.borrow_mut().line_item_id = 0x55;
    let p = building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 5);
    r.mgr.do_occupant_inserted(&p);
    assert_eq!(r.mgr.parks.borrow().len(), 1);
    let line = r.dept.lines.borrow()[0].1.clone();
    assert_eq!(*r.dept.created.borrow(), vec![0x55]);
    assert_eq!((line.expenses.get(), line.secondary.get()), (120, 1));
    assert_eq!(*line.display.borrow(), vec![(2, true)]);
}

/// Behaviour: a second park of the same line adds to the existing line item. Why: the existing line item is found by id and only the cost and the count change.
#[test]
fn second_park_reuses_the_line() {
    let r = rig();
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 5));
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_PARK, 2.0, 2.0, 5));
    assert_eq!(r.dept.created.borrow().len(), 1);
    let line = r.dept.lines.borrow()[0].1.clone();
    assert_eq!((line.expenses.get(), line.secondary.get()), (240, 2));
}

/// Behaviour: a park whose budget item has no line takes the building type as its line. Why: a zero line id is replaced by the building type and written back to the budget item.
#[test]
fn park_without_a_line_gets_its_building_type() {
    let r = rig();
    r.budget.item.borrow_mut().line_item_id = 0;
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 42));
    assert_eq!(*r.budget.changed.borrow(), vec![(3, 42)]);
    assert_eq!(*r.dept.created.borrow(), vec![42]);
}

/// Behaviour: a park with no line and building type zero is listed but costs nothing. Why: after taking the building type the line is still zero, so `DoOccupantInserted` stops before any line item.
#[test]
fn park_with_building_type_zero_has_no_line() {
    let r = rig();
    r.budget.item.borrow_mut().line_item_id = 0;
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 0));
    assert_eq!(r.mgr.parks.borrow().len(), 1);
    assert!(r.dept.created.borrow().is_empty());
}

/// Behaviour: a park without a budget item for its purpose is listed but not charged. Why: the line bookkeeping runs only when `GetBudgetItemForPurpose` succeeds.
#[test]
fn park_without_a_budget_item_is_not_charged() {
    let r = rig();
    r.budget.has_item.set(false);
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 5));
    assert_eq!(r.mgr.parks.borrow().len(), 1);
    assert!(r.dept.lines.borrow().is_empty());
}

/// Behaviour: a zoo goes to the zoo list only. Why: group 0x1702 buildings are listed as zoos with no budget line.
#[test]
fn inserted_zoo_goes_to_the_zoo_list() {
    let r = rig();
    r.mgr.do_occupant_inserted(&building(OCCUPANT_GROUP_ZOO, 1.0, 1.0, 5));
    assert!(r.mgr.parks.borrow().is_empty());
    assert_eq!(r.mgr.zoos.borrow().len(), 1);
    assert!(r.dept.lines.borrow().is_empty());
}

/// Behaviour: occupants that are not buildings are ignored. Why: both lists take only occupants of the building type.
#[test]
fn non_buildings_are_ignored() {
    let r = rig();
    let o: Rc<dyn OccupantInterface> =
        Rc::new(Occ { ty: 0x1234, group: OCCUPANT_GROUP_PARK, pos: [0.0; 3], building_type: 1 });
    r.mgr.do_occupant_inserted(&o);
    assert!(r.mgr.parks.borrow().is_empty());
}

/// Behaviour: removing a park takes back its cost and count. Why: `DoOccupantRemoved` subtracts the cost from the line and decrements its secondary count.
#[test]
fn removed_park_refunds_its_line() {
    let r = rig();
    let p = building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 5);
    r.mgr.do_occupant_inserted(&p);
    r.mgr.do_occupant_removed(&p);
    assert!(r.mgr.parks.borrow().is_empty());
    let line = r.dept.lines.borrow()[0].1.clone();
    assert_eq!((line.expenses.get(), line.secondary.get()), (0, 0));
}

/// Behaviour: removing a park listed twice removes both entries. Why: the original uses list remove, which erases every equal entry.
#[test]
fn removing_erases_every_duplicate() {
    let r = rig();
    let p = building(OCCUPANT_GROUP_PARK, 1.0, 1.0, 5);
    r.mgr.parks.borrow_mut().push(Some(p.clone()));
    r.mgr.parks.borrow_mut().push(Some(p.clone()));
    r.mgr.do_occupant_removed(&p);
    assert!(r.mgr.parks.borrow().is_empty());
}

/// Behaviour: removing a zoo takes it off the zoo list. Why: group 0x1702 buildings are removed from the zoos the same way.
#[test]
fn removed_zoo_leaves_the_list() {
    let r = rig();
    let z = building(OCCUPANT_GROUP_ZOO, 1.0, 1.0, 5);
    r.mgr.do_occupant_inserted(&z);
    r.mgr.do_occupant_removed(&z);
    assert!(r.mgr.zoos.borrow().is_empty());
}

/// Behaviour: loading the tuning with no exemplar fails and keeps the defaults. Why: `ReadTuningParams` returns false when the exemplar is missing, leaving threshold and curve alone.
#[test]
fn missing_tuning_exemplar_keeps_the_defaults() {
    let _w = World::builder().no_resources().build();
    let m = ParkManager::new();
    assert!(!m.read_tuning_params());
    assert!((m.threshold.get() - 0.25).abs() < f32::EPSILON);
}

/// Behaviour: the save starts with version 2 and an empty city loads back empty. Why: Write puts the u16 version 2 before the two occupant lists, and Read accepts exactly that version.
#[test]
fn empty_save_round_trips_with_version_two() {
    let m = ParkManager::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*m, 1, 2, 3));
    assert_eq!(&seg.record(1, 2, 3).unwrap()[..2], &2u16.to_le_bytes());
    let b = ParkManager::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert!(b.parks.borrow().is_empty() && b.zoos.borrow().is_empty());
}

/// Behaviour: a park list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_park_list_count_fails_the_load() {
    let mut rec = 2u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&10_000_000u32.to_le_bytes()); // parks
    rec.extend_from_slice(&0u32.to_le_bytes()); // zoos
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, rec);
    assert!(!seg.read(&*ParkManager::new(), 1, 2, 3));
}

/// Behaviour: a save of another version is refused. Why: Read returns false unless the version is 2.
#[test]
fn other_save_versions_are_refused() {
    let m = ParkManager::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*m, 1, 2, 3));
    let mut bytes = seg.record(1, 2, 3).unwrap();
    bytes[..2].copy_from_slice(&1u16.to_le_bytes());
    seg.set_record(1, 2, 3, bytes);
    assert!(!seg.read(&*ParkManager::new(), 1, 2, 3));
}
