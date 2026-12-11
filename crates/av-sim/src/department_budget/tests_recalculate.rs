//! `RecalculateAllLineItemCurrentExpenses` without the community fixes: the current expenses of the
//! locally funded lines from their objects' budget items, and when the department's funding slider
//! follows the result. Expected values worked out by hand from the original's
//! `DepartmentBudget::RecalculateAllLineItemCurrentExpenses`.
use super::*;
use av_testkit::World;
use av_testkit::api::{FakeBudgetSimulatorInterface, FakePropertyHolderInterface};
use framework::libcxx::ByAddress;

/// A funded object.
struct Holder;
impl Object for Holder {}
impl FakePropertyHolderInterface for Holder {}

/// Per object (by address), its budget items: (department, line item, cost, local funding).
type Entries = Vec<(usize, Vec<(u32, u32, i64, f32)>)>;

/// The budget simulator: hands out each object's budget items and has no item for a purpose, so
/// a funding change leaves the objects' local funding alone.
struct Bsim(Entries);
impl Object for Bsim {}
impl FakeBudgetSimulatorInterface for Bsim {
    fn get_budget_item_info(
        &self,
        holder: Option<&Rc<dyn PropertyHolderInterface>>,
        out: &mut Vec<BudgetSimulator_BudgetItem>,
    ) -> bool {
        let at = Rc::as_ptr(holder.expect("a funded object")).cast::<()>() as usize;
        let items = &self.0.iter().find(|e| e.0 == at).expect("a known object").1;
        out.extend(items.iter().map(|&(department_id, line_item_id, cost, local_funding)| {
            BudgetSimulator_BudgetItem { department_id, line_item_id, cost, local_funding, ..Default::default() }
        }));
        true
    }
    fn get_budget_item_for_purpose(
        &self,
        _holder: Option<&Rc<dyn PropertyHolderInterface>>,
        _purpose: u32,
        _out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        false
    }
    fn funding_percentage_changed(&self, _department: Option<&Rc<dyn DepartmentBudgetInterface>>) {}
}

/// A line item `id` of department 7: locally funded of type `kind`, or (with `kind` None) a
/// plain line, with `full` and `current` expenses.
fn line(dept: &DepartmentBudget, id: u32, kind: Option<u32>, full: i64, current: i64) -> Rc<LineItem> {
    let li = LineItem::with_id(id);
    li.put_is_local_funding_item(kind.is_some());
    li.put_type_(kind.unwrap_or(0));
    li.put_full_expenses(full);
    li.put_current_expenses(current);
    dept.line_items.borrow_mut().insert(id, li.clone());
    li
}

struct Case {
    dept: Rc<DepartmentBudget>,
    building: Rc<LineItem>,
    fixed: Rc<LineItem>,
    _world: World,
}

/// Department 7 at 100% funding (at most 120%) with a building line 2 (full 800), a type-1 local
/// line 3 and a plain line 5 (full 100, current 100), and one funded object per entry of
/// `objects`, whose budget items are given there.
fn department(objects: &[Vec<(u32, u32, i64, f32)>]) -> Case {
    let holders: Vec<Rc<dyn PropertyHolderInterface>> =
        objects.iter().map(|_| Rc::new(Holder) as Rc<dyn PropertyHolderInterface>).collect();
    let entries: Entries =
        holders.iter().zip(objects).map(|(h, items)| (Rc::as_ptr(h).cast::<()>() as usize, items.clone())).collect();
    let world = World::builder().bus().budget_sim(Rc::new(Bsim(entries))).build();
    let dept = DepartmentBudget::new();
    dept.set_department_id(7);
    dept.put_funding_percentage(1.0);
    dept.put_max_allowed_funding_percentage(1.2);
    let building = line(&dept, 2, Some(0), 800, 0);
    line(&dept, 3, Some(1), 0, 0);
    let fixed = line(&dept, 5, None, 100, 100);
    for h in holders {
        dept.funded_objects.borrow_mut().insert((ByAddress(h), 5));
    }
    Case { dept, building, fixed, _world: world }
}

/// The objects of the summing tests: 300 at 100%, 333 at 50% (plus an item of another department
/// and one of the type-1 line), and 7 at 33.3%.
const OBJECTS: [&[(u32, u32, i64, f32)]; 3] =
    [&[(7, 2, 300, 1.0)], &[(7, 2, 333, 0.5), (8, 2, 999, 1.0), (7, 3, 50, 1.0)], &[(7, 2, 7, 0.333)]];

fn objects() -> Vec<Vec<(u32, u32, i64, f32)>> {
    OBJECTS.iter().map(|o| o.to_vec()).collect()
}

/// Behaviour: a building line's current expenses are the sum over its objects of local funding *
/// 100 * cost, accumulated in single precision and truncated after each object (30000 + 16650 +
/// 233.1 gives 46883), divided by 100 (468). Items of another department or of a line that is not
/// a type-0 local line are ignored. The department total, 568 of 900, is 63.1%, within half a
/// point of a 63% slider, so nothing else changes.
/// Why: the original sums `(float)total + (float)cost * (funding * 100)` into an int64 per line and
/// stores total / 100 (0 when negative); it only keeps the items of its own department whose line
/// is in its map of type-0 local lines.
#[test]
fn building_lines_sum_their_objects() {
    let c = department(&objects());
    c.dept.put_funding_percentage(0.63);
    c.dept.recalculate_all_line_item_current_expenses();
    assert_eq!((c.building.current_expenses(), c.building.full_expenses()), (468, 800));
    assert_eq!(c.dept.funding_percentage(), 0.63);
    assert_eq!(c.fixed.current_expenses(), 100);
}

/// Behaviour: the same department with the slider at 100%: 63.1% is more than half a point away
/// and 568 is 332 away from 900, more than the 4 counted items (the plain line and the three
/// summed items) + 2, so the slider moves to 63.1% and the plain line's current expenses follow
/// (100 * 0.631 + 0.5 -> 63).
/// Why: the original counts each plain line and each summed item, and calls
/// SetFundingPercentage(min(max * 100, max(0, actual)) * 0.01) when |actual - pct * 100| > 0.5
/// and |current - pct * full| > count + 2.
#[test]
fn the_slider_follows_the_actual_spending() {
    let c = department(&objects());
    c.dept.recalculate_all_line_item_current_expenses();
    let actual = 100.0f32 * 568.0 / 900.0;
    assert_eq!(c.dept.funding_percentage(), actual * 0.01);
    assert_eq!(c.fixed.current_expenses(), 63);
}

/// Behaviour: a negative sum gives 0 current expenses.
/// Why: the original stores `total / 100` only when it is not negative, else 0.
#[test]
fn a_negative_sum_gives_no_expenses() {
    let c = department(&[vec![(7, 2, 300, -1.0)]]);
    c.building.put_current_expenses(55);
    // 100 of 900 is 11.1%: the slider stays, so the 0 is the recalculation's own.
    c.dept.put_funding_percentage(0.111);
    c.dept.recalculate_all_line_item_current_expenses();
    assert_eq!(c.building.current_expenses(), 0);
    assert_eq!(c.dept.funding_percentage(), 0.111);
}

/// Behaviour: the department total 895 of 900 (99.4%) moves the slider when only 2 items are
/// counted (5 away, more than 2 + 2) but not when 4 are (5 is not more than 4 + 2).
/// Why: the second condition of the original compares |current - pct * full| with the number of
/// counted items plus 2.
#[test]
fn the_slider_tolerates_one_unit_per_counted_item() {
    let one = department(&[vec![(7, 2, 795, 1.0)]]);
    one.dept.recalculate_all_line_item_current_expenses();
    assert_eq!(one.dept.funding_percentage(), (100.0f32 * 895.0 / 900.0) * 0.01);

    let three = department(&[vec![(7, 2, 395, 1.0)], vec![(7, 2, 200, 1.0)], vec![(7, 2, 200, 1.0)]]);
    three.dept.recalculate_all_line_item_current_expenses();
    assert_eq!(three.building.current_expenses(), 795);
    assert_eq!(three.dept.funding_percentage(), 1.0);
}

/// Behaviour: within half a point of the slider nothing moves, however far the money is.
/// Why: the first condition of the original is |100 * current / full - pct * 100| > 0.5.
#[test]
fn half_a_point_of_drift_is_ignored() {
    // 896 of 900 is 99.56%.
    let c = department(&[vec![(7, 2, 796, 1.0)]]);
    c.dept.recalculate_all_line_item_current_expenses();
    assert_eq!(c.building.current_expenses(), 796);
    assert_eq!(c.dept.funding_percentage(), 1.0);
}
