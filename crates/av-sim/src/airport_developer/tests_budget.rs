//! The airport's budget behaviour: the funding ratio of line item 1 scales the usage values and the
//! maintenance cost, and the required budget lands in the line item's full expenses.
use super::tests_support::*;
use super::*;

const RULES: [Rule; 3] = [(100, 100), (250, 300), (400, 1000)];

fn trips_and_capacity(r: &Rig, lot: &Rc<dyn LotInterface>) -> (bool, u32, u32) {
    let (mut trips, mut capacity) = (7u32, 7u32);
    let found = r.dev.get_airport_usage_values(Some(lot), &mut trips, &mut capacity);
    (found, trips, capacity)
}

/// Behaviour: a missing funding line item or a zero full budget means a ratio of one. Why: the original only divides when the full expenses are above zero and otherwise uses 1.0.
#[test]
fn funding_ratio_defaults_to_one() {
    assert_eq!(funding_ratio(None), 1.0);
    let line: Rc<dyn LineItemInterface> = Rc::new(Line::default());
    assert_eq!(funding_ratio(Some(&line)), 1.0);
    let line = Line::default();
    line.current.set(50);
    line.full.set(-10);
    let line: Rc<dyn LineItemInterface> = Rc::new(line);
    assert_eq!(funding_ratio(Some(&line)), 1.0, "negative full expenses count as no budget");
}

/// Behaviour: the funding ratio is current over full expenses, also above one when over-funded. Why: the original divides the two 64-bit values as floats with no clamp.
#[test]
fn funding_ratio_is_current_over_full() {
    let r = rig(1, &RULES, 50, 100);
    let line: Rc<dyn LineItemInterface> = r.line.clone();
    assert_eq!(funding_ratio(Some(&line)), 0.5);
    r.line.current.set(150);
    assert_eq!(funding_ratio(Some(&line)), 1.5);
    r.line.current.set(0);
    assert_eq!(funding_ratio(Some(&line)), 0.0);
}

/// Behaviour: asking about a lot that is not a port lot reports not found and zeroes both outputs. Why: the base zeroes capacity and trips before looking and the airport returns at once when nothing was found.
#[test]
fn usage_values_of_an_unknown_lot_are_zero() {
    let r = rig(1, &RULES, 100, 100);
    add_lot(&r, 0, 50);
    let other: Rc<dyn LotInterface> = Rc::new(TestLot);
    assert_eq!(trips_and_capacity(&r, &other), (false, 0, 0));
    let (mut trips, mut capacity) = (7u32, 7u32);
    assert!(!r.dev.get_airport_usage_values(None, &mut trips, &mut capacity));
    assert_eq!((trips, capacity), (0, 0));
}

/// Behaviour: with a full budget the capacity is the stage's trip capacity and trips are reported as they are. Why: a ratio of one leaves the capacity untouched.
#[test]
fn usage_values_at_full_funding() {
    let r = rig(1, &RULES, 100, 100);
    let (_, lot) = add_lot(&r, 1, 120);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 120, 300));
}

/// Behaviour: trips above the capacity are clamped to it. Why: both the base and the airport end with "if trips > capacity, trips = capacity".
#[test]
fn usage_values_clamp_trips_to_capacity() {
    let r = rig(1, &RULES, 100, 100);
    let (_, lot) = add_lot(&r, 0, 150);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 100, 100));
}

/// Behaviour: under-funding shrinks the capacity by the funding ratio and trips follow it down. Why: the airport multiplies the stage capacity by current over full expenses and clamps trips again.
#[test]
fn usage_values_shrink_with_under_funding() {
    let r = rig(1, &RULES, 50, 100);
    let (_, lot) = add_lot(&r, 0, 80);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 50, 50));
}

/// Behaviour: over-funding raises the capacity above the stage's trip capacity. Why: the ratio is not clamped to one, so the product grows.
#[test]
fn usage_values_grow_with_over_funding() {
    let r = rig(1, &RULES, 150, 100);
    let (_, lot) = add_lot(&r, 0, 80);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 80, 150));
}

/// Behaviour: the scaled capacity drops the fraction. Why: the original converts the float product back to an integer by truncation (1/3 of 100 is 33).
#[test]
fn usage_values_truncate_the_scaled_capacity() {
    let r = rig(1, &RULES, 1, 3);
    let (_, lot) = add_lot(&r, 0, 90);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 33, 33));
}

/// Behaviour: without a full budget (zero or negative) the capacity is not scaled. Why: the scaling only happens when full expenses are above zero.
#[test]
fn usage_values_ignore_a_missing_budget() {
    let r = rig(1, &RULES, 40, 0);
    let (_, lot) = add_lot(&r, 0, 80);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 80, 100));
    r.line.full.set(-5);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 80, 100));
}

/// Behaviour: without a line item the capacity is not scaled. Why: the original checks the line item pointer before reading it.
#[test]
fn usage_values_without_a_line_item() {
    let r = rig(1, &RULES, 40, 100);
    let dept = Rc::new(Dept::default());
    *r.dev.budget.department.borrow_mut() = Some(dept);
    let (_, lot) = add_lot(&r, 2, 500);
    assert_eq!(trips_and_capacity(&r, &lot), (true, 500, 1000));
}

/// Behaviour: the maintenance cost of a lot is the monthly cost of its current stage. Why: the original reads the cost of the rule at the lot's stage.
#[test]
fn maintenance_cost_follows_the_stage() {
    let r = rig(1, &RULES, 100, 100);
    let (a, lot_a) = add_lot(&r, 0, 0);
    let (_, lot_b) = add_lot(&r, 2, 0);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot_a)), 100);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot_b)), 400);
    a.borrow_mut().stage = 1;
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot_a)), 250);
}

/// Behaviour: the maintenance cost is scaled by the funding ratio and truncated. Why: the original computes current / full * cost in float and converts back to an integer.
#[test]
fn maintenance_cost_is_scaled_by_funding() {
    let r = rig(1, &RULES, 25, 100);
    let (_, lot) = add_lot(&r, 1, 0);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot)), 62, "250 * 0.25 = 62.5 truncated");
    r.line.current.set(200);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot)), 500);
}

/// Behaviour: a lot that is not a port lot costs nothing, whatever the funding. Why: the cost starts at zero and zero times any ratio is zero.
#[test]
fn maintenance_cost_of_an_unknown_lot_is_zero() {
    let r = rig(1, &RULES, 25, 100);
    add_lot(&r, 1, 0);
    let other: Rc<dyn LotInterface> = Rc::new(TestLot);
    assert_eq!(r.dev.get_maintenance_cost(Some(&other)), 0);
}

/// Behaviour: with no budget the full maintenance cost is charged. Why: the scaling is skipped for full expenses of zero or less.
#[test]
fn maintenance_cost_without_a_budget_is_unscaled() {
    let r = rig(1, &RULES, 25, 0);
    let (_, lot) = add_lot(&r, 1, 0);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot)), 250);
}

/// Behaviour: updating the budget sets the line item's full expenses to the sum of all lots' stage costs. Why: the original stores the required budget in line item 1.
#[test]
fn update_budget_sets_the_required_budget() {
    let r = rig(1, &RULES, 0, 5);
    add_lot(&r, 0, 0);
    add_lot(&r, 1, 0);
    add_lot(&r, 2, 0);
    r.dev.update_budget();
    assert_eq!(r.line.full.get(), 100 + 250 + 400);
}

/// Behaviour: with no airports the required budget is zero. Why: the sum over an empty lot list is zero.
#[test]
fn update_budget_with_no_lots_is_zero() {
    let r = rig(1, &RULES, 0, 5);
    r.dev.update_budget();
    assert_eq!(r.line.full.get(), 0);
}

/// Behaviour: updating the budget leaves the current expenses alone. Why: only the full expenses are written.
#[test]
fn update_budget_keeps_the_current_expenses() {
    let r = rig(1, &RULES, 33, 5);
    add_lot(&r, 1, 0);
    r.dev.update_budget();
    assert_eq!(r.line.current.get(), 33);
}

/// Behaviour: the allocated funding is the line item's current expenses. Why: the original returns the current expenses of line item 1.
#[test]
fn allocated_funding_is_the_current_expenses() {
    let r = rig(1, &RULES, 777, 1000);
    assert_eq!(r.dev.get_allocated_funding(), 777);
    r.line.current.set(-4);
    assert_eq!(r.dev.get_allocated_funding(), -4);
}
