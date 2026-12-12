//! Department budget behaviour a player sees: the funding slider, the line items under it and their money columns.
use super::*;
use crate::budget_simulator::BudgetSimulator;
use av_testkit::World;

/// A department on a bus and a real budget simulator, like the game wires them.
fn setup() -> (World, Rc<DepartmentBudget>) {
    let sim = BudgetSimulator::new();
    let w = World::builder().bus().budget_sim(sim).build();
    let d = DepartmentBudget::new();
    d.init();
    (w, d)
}

fn pct(v: f32) -> Percentage {
    Percentage(v)
}

fn changes(w: &World, id: u32) -> usize {
    w.sent().iter().filter(|m| m.id == id).count()
}

/// Behaviour: a new department funds at 100% with a 100% ceiling, is not fixed and has id 0.
/// Why: the original constructor zeroes everything except the two percentages, which start at 1.0.
#[test]
fn a_new_department_starts_fully_funded() {
    let (_w, d) = setup();
    assert_eq!(d.get_funding_percentage().0, 1.0);
    assert_eq!(d.get_max_allowed_funding_percentage().0, 1.0);
    assert!(!d.get_is_fixed_funding());
    assert_eq!(d.get_department_id(), 0);
    assert_eq!(d.get_budget_group(), 0);
}

/// Behaviour: department id and budget group read back what was stored.
/// Why: the original getters return the stored fields unchanged.
#[test]
fn id_and_group_read_back() {
    let (_w, d) = setup();
    d.set_department_id(0x1234);
    d.set_budget_group(7);
    assert_eq!(d.get_department_id(), 0x1234);
    assert_eq!(d.get_budget_group(), 7);
}

/// Behaviour: the funding percentage below zero is stored as zero.
/// Why: the original clamps the new value to at least 0 before storing it.
#[test]
fn funding_below_zero_clamps_to_zero() {
    let (_w, d) = setup();
    d.set_funding_percentage(&pct(-0.5), 0);
    assert_eq!(d.get_funding_percentage().0, 0.0);
}

/// Behaviour: the funding percentage above the ceiling is stored as the ceiling.
/// Why: the original caps the new value at the maximum allowed percentage.
#[test]
fn funding_above_the_maximum_clamps_to_it() {
    let (_w, d) = setup();
    d.set_max_allowed_funding_percentage(&pct(1.5));
    d.set_funding_percentage(&pct(2.0), 0);
    assert_eq!(d.get_funding_percentage().0, 1.5);
}

/// Behaviour: lowering the ceiling does not move the current funding.
/// Why: the original maximum setter only stores the new ceiling.
#[test]
fn changing_the_maximum_leaves_the_current_funding() {
    let (_w, d) = setup();
    d.set_max_allowed_funding_percentage(&pct(0.5));
    assert_eq!(d.get_funding_percentage().0, 1.0);
    assert_eq!(d.get_max_allowed_funding_percentage().0, 0.5);
}

/// Behaviour: a department with fixed funding ignores the slider and sends nothing.
/// Why: the original returns before storing or notifying when the fixed flag is set.
#[test]
fn fixed_funding_ignores_the_slider() {
    let (w, d) = setup();
    d.set_fixed_funding(true);
    assert!(d.get_is_fixed_funding());
    d.set_funding_percentage(&pct(0.4), 0);
    assert_eq!(d.get_funding_percentage().0, 1.0);
    assert_eq!(changes(&w, MSG_FUNDING_PERCENTAGE_CHANGED), 0);
}

/// Behaviour: setting the percentage it already has does nothing and sends no message.
/// Why: the original compares the clamped value with the stored one and returns when they are equal.
#[test]
fn unchanged_funding_sends_no_message() {
    let (w, d) = setup();
    d.set_funding_percentage(&pct(1.0), 0);
    assert_eq!(changes(&w, MSG_FUNDING_PERCENTAGE_CHANGED), 0);
}

/// Behaviour: a changed percentage posts exactly one funding-changed message with the department id and the caller's payload.
/// Why: the original ends `SetFundingPercentage` with SendBudgetChangeMessage(funding changed, payload).
#[test]
fn a_changed_percentage_posts_one_message() {
    let (w, d) = setup();
    d.set_department_id(9);
    d.set_funding_percentage(&pct(0.5), 77);
    let sent: Vec<_> = w.sent().into_iter().filter(|m| m.id == MSG_FUNDING_PERCENTAGE_CHANGED).collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].posted);
    assert_eq!(sent[0].data(2), 9);
    assert_eq!(sent[0].data(3), 77);
}

/// Behaviour: a clamped request that lands on the stored value sends nothing.
/// Why: the original compares after clamping, so 3.0 against a ceiling of 1.0 equals the stored 1.0.
#[test]
fn a_request_clamped_to_the_current_value_is_a_no_op() {
    let (w, d) = setup();
    d.set_funding_percentage(&pct(3.0), 0);
    assert_eq!(d.get_funding_percentage().0, 1.0);
    assert_eq!(changes(&w, MSG_FUNDING_PERCENTAGE_CHANGED), 0);
}

/// Behaviour: a new line item has display flags 5, zero money, type 0 and the requested id and local flag.
/// Why: the original constructor sets the flags field to 5 and zeroes everything else.
#[test]
fn a_new_line_item_starts_empty() {
    let (_w, d) = setup();
    let li = d.create_line_item(0x42, true).unwrap();
    assert_eq!(li.get_id(), 0x42);
    assert!(li.is_local_funding_item());
    assert_eq!(li.get_display_flags(), 5);
    assert_eq!(
        (li.get_full_expenses(), li.get_current_expenses(), li.get_income(), li.get_secondary_info_field()),
        (0, 0, 0, 0)
    );
    assert_eq!(li.get_type().0, 0);
}

/// Behaviour: a line item is found by its id and an unknown id gives nothing.
/// Why: the original `GetLineItem` looks the id up in the department's map.
#[test]
fn line_items_are_found_by_id() {
    let (_w, d) = setup();
    d.create_line_item(3, false).unwrap();
    assert_eq!(d.get_line_item(3).unwrap().get_id(), 3);
    assert!(d.get_line_item(4).is_none());
}

/// Behaviour: all line items come back in ascending id order and the output list is cleared first.
/// Why: the original keeps the items in a map ordered by id and clears the caller's vector before filling it.
#[test]
fn all_line_items_come_back_in_id_order() {
    let (_w, d) = setup();
    for id in [9, 2, 5] {
        d.create_line_item(id, false).unwrap();
    }
    let mut out = vec![d.create_line_item(100, false).unwrap()];
    d.get_all_line_items(&mut out);
    let ids: Vec<i32> = out.iter().map(|l| l.get_id()).collect();
    assert_eq!(ids, [2, 5, 9, 100]);
}

/// Behaviour: removing a line item drops it and removing an unknown id changes nothing.
/// Why: the original `RemoveLineItem` erases the id from the map only when it is present.
#[test]
fn removing_a_line_item_drops_it() {
    let (_w, d) = setup();
    d.create_line_item(1, false).unwrap();
    d.create_line_item(2, false).unwrap();
    d.remove_line_item(1);
    d.remove_line_item(77);
    assert!(d.get_line_item(1).is_none());
    assert!(d.get_line_item(2).is_some());
}

/// Behaviour: creating an item under an existing id replaces what the department shows for that id.
/// Why: the original stores the new item with map operator[], overwriting the entry.
#[test]
fn creating_under_an_existing_id_replaces_the_item() {
    let (_w, d) = setup();
    d.create_line_item(1, false).unwrap().set_income(50);
    d.create_line_item(1, true).unwrap();
    assert_eq!(d.get_total_income(), 0);
    assert!(d.get_line_item(1).unwrap().is_local_funding_item());
}

/// Behaviour: ideal funding sums the full expenses, total expenses sums the current ones and total income sums the incomes.
/// Why: the original loops over every line item adding the matching column.
#[test]
fn department_totals_sum_the_line_items() {
    let (_w, d) = setup();
    let a = d.create_line_item(1, false).unwrap();
    let b = d.create_line_item(2, false).unwrap();
    a.set_full_expenses(1000);
    b.set_full_expenses(500);
    a.set_income(30);
    b.add_to_income(12);
    assert_eq!(d.get_ideal_monthly_funding(), 1500);
    assert_eq!(d.get_total_expenses(), 1500);
    assert_eq!(d.get_total_income(), 42);
}

/// Behaviour: an empty department has zero ideal funding, expenses and income.
/// Why: the original sums start at zero and there is nothing to add.
#[test]
fn an_empty_department_totals_zero() {
    let (_w, d) = setup();
    assert_eq!((d.get_ideal_monthly_funding(), d.get_total_expenses(), d.get_total_income()), (0, 0, 0));
}

/// Behaviour: full expenses of a normal item set its current expenses to the full amount times the funding, truncated.
/// Why: the original `SetFullExpenses` stores (long)(percentage * full) in double precision for items that are not locally funded.
#[test]
fn full_expenses_scale_current_by_funding_and_truncate() {
    let (_w, d) = setup();
    d.set_funding_percentage(&pct(0.5), 0);
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(3);
    assert_eq!(li.get_full_expenses(), 3);
    assert_eq!(li.get_current_expenses(), 1);
}

/// Behaviour: full expenses of a locally funded item leave its current expenses alone.
/// Why: the original skips the scaling when the local-funding flag is set; the objects drive that column.
#[test]
fn full_expenses_of_a_local_item_keep_current() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, true).unwrap();
    li.set_full_expenses(900);
    assert_eq!((li.get_full_expenses(), li.get_current_expenses()), (900, 0));
}

/// Behaviour: adding to full expenses accumulates and refreshes current expenses.
/// Why: the original `AddToFullExpenses` calls `SetFullExpenses` with the sum.
#[test]
fn adding_to_full_expenses_accumulates() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.add_to_full_expenses(400);
    li.add_to_full_expenses(-150);
    assert_eq!((li.get_full_expenses(), li.get_current_expenses()), (250, 250));
}

/// Behaviour: changing an item's full expenses tells the budget that needed funding changed.
/// Why: the original `SetFullExpenses` ends with SendBudgetChangeMessage(needed funding changed).
#[test]
fn full_expenses_post_needed_funding_changed() {
    let (w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(10);
    assert_eq!(changes(&w, MSG_NEEDED_FUNDING_CHANGED), 1);
}

/// Behaviour: a negative income is stored as zero.
/// Why: the original `SetIncome` stores 0 when the amount is below zero.
#[test]
fn set_income_clamps_negative_to_zero() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_income(100);
    li.set_income(-5);
    assert_eq!(li.get_income(), 0);
}

/// Behaviour: adding to income is not clamped and may go below zero.
/// Why: the original `AddToIncome` adds the amount with no check.
#[test]
fn add_to_income_is_not_clamped() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.add_to_income(10);
    li.add_to_income(-25);
    assert_eq!(li.get_income(), -15);
}

/// Behaviour: income changes post the needed-funding message.
/// Why: both `SetIncome` and `AddToIncome` end with SendBudgetChangeMessage(needed funding changed).
#[test]
fn income_changes_post_needed_funding_changed() {
    let (w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_income(1);
    li.add_to_income(1);
    assert_eq!(changes(&w, MSG_NEEDED_FUNDING_CHANGED), 2);
}

/// Behaviour: display flag bits turn on and off individually.
/// Why: the original ORs the bits in when enabled and clears them with AND NOT when disabled.
#[test]
fn display_flags_set_and_clear_bits() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_display_flag(0x2, true);
    assert_eq!(li.get_display_flags(), 7);
    li.set_display_flag(0x1, false);
    assert_eq!(li.get_display_flags(), 6);
    li.set_display_flag(0x1, false);
    assert_eq!(li.get_display_flags(), 6);
}

/// Behaviour: type and secondary info read back what was set.
/// Why: the original setters store the fields the getters return.
#[test]
fn type_and_secondary_info_read_back() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_type(LineItem_LineItemType(1));
    li.set_secondary_info_field(-99);
    assert_eq!(li.get_type().0, 1);
    assert_eq!(li.get_secondary_info_field(), -99);
}

/// Behaviour: moving the slider rescales current expenses of normal items by rounding to the nearest whole amount.
/// Why: the original sets current to (long)((float)full * pct + 0.5f) for items that are neither local nor type 1, so 3 at 50% gives 2.
#[test]
fn slider_rescales_current_expenses_rounding_to_nearest() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(3);
    d.set_funding_percentage(&pct(0.5), 0);
    assert_eq!(li.get_current_expenses(), 2);
}

/// Behaviour: the slider leaves locally funded items and type 1 items alone.
/// Why: the original loop skips items with the local flag and items whose type is 1.
#[test]
fn slider_skips_local_and_type_one_items() {
    let (_w, d) = setup();
    let normal = d.create_line_item(1, false).unwrap();
    let local = d.create_line_item(2, true).unwrap();
    let fixed = d.create_line_item(3, false).unwrap();
    fixed.set_type(LineItem_LineItemType(1));
    normal.set_full_expenses(1000);
    fixed.set_full_expenses(1000);
    local.set_full_expenses(1000);
    LineItem::concrete_of(&local).unwrap().put_current_expenses(777);
    d.set_funding_percentage(&pct(0.25), 0);
    assert_eq!(normal.get_current_expenses(), 250);
    assert_eq!(fixed.get_current_expenses(), 1000);
    assert_eq!(local.get_current_expenses(), 777);
}

/// Behaviour: a department at zero funding spends nothing on normal items.
/// Why: the original multiplies by 0.0 and adds 0.5, which truncates to 0.
#[test]
fn zero_funding_zeroes_normal_expenses() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(1234);
    d.set_funding_percentage(&pct(0.0), 0);
    assert_eq!(li.get_current_expenses(), 0);
    assert_eq!(d.get_ideal_monthly_funding(), 1234);
}

/// Behaviour: with fixed funding the slider does not rescale items either.
/// Why: the original returns before touching any item when the fixed flag is on.
#[test]
fn fixed_funding_keeps_item_expenses() {
    let (_w, d) = setup();
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(100);
    d.set_fixed_funding(true);
    d.set_funding_percentage(&pct(0.1), 0);
    assert_eq!(li.get_current_expenses(), 100);
}

/// Behaviour: shutting the department down empties its line items and is safe to repeat.
/// Why: the original Shutdown releases every item, clears the map and returns true; a second call finds the flag clear and returns true.
#[test]
fn shutdown_empties_the_department_and_repeats_safely() {
    let (_w, d) = setup();
    d.create_line_item(1, false).unwrap();
    d.create_line_item(2, false).unwrap();
    assert!(d.shutdown());
    assert!(d.get_line_item(1).is_none());
    assert_eq!(d.get_total_expenses(), 0);
    assert!(d.shutdown());
}

/// Behaviour: init marks the department initialised and always succeeds.
/// Why: the original Init sets the flag if clear and returns true.
#[test]
fn init_is_idempotent() {
    let d = DepartmentBudget::new();
    assert!(d.init());
    assert!(d.init());
    assert!(d.initialized());
}

/// A building development simulator that names every building type with an empty name.
struct Names;
impl framework::Object for Names {}
impl av_testkit::api::FakeBuildingDevelopmentSimulatorInterface for Names {
    fn get_building_name(&self, _building_type: u32) -> EngineString {
        EngineString::new()
    }
}

/// Behaviour: a mod removes a building-type line (made for a building type, or read from a save that had one) and
/// is refused the fixed lines a simulator keeps, named or not; an unknown line is no removal.
/// Why: the game creates a building-type line again when a building of its type is funded, so removing a phantom
/// one is safe; a simulator's own line is read on every pass and never created again.
#[test]
fn a_mod_removes_only_building_type_lines() {
    use super::remove_line_item_for_mod;
    use avenue_mod_api::support::SIMULATOR_LINE;
    let _w = World::builder().bus().budget_sim(BudgetSimulator::new()).building_development_sim(Rc::new(Names)).build();
    let d = DepartmentBudget::new();
    d.init();
    d.create_line_item_for_building_type(0x1234_5678, true).expect("a building-type line");
    d.create_line_item(1, true).expect("an unnamed simulator line");
    d.create_line_item(2, false).expect("a named simulator line").set_name(0x6a3f_f01c, 0x2a75_f757);
    // A phantom from a save: a building-type line whose plugin is gone, read back with its name ids.
    let saved = LineItem::with_id(0x0abc_0000);
    saved.put_name_group(0);
    saved.put_name_instance(0x0abc_0000);
    let ram = av_testkit::ram::RamSegment::new();
    assert!(ram.write(&*saved, 1, 2, 3), "the line is written");
    let read = LineItem::new();
    assert!(ram.read(&*read, 1, 2, 3), "the line is read");
    d.line_items.borrow_mut().insert(0x0abc_0000, read);

    assert_eq!(remove_line_item_for_mod(&*d, 0x1234_5678), Ok(true));
    assert_eq!(remove_line_item_for_mod(&*d, 0x0abc_0000), Ok(true), "the saved phantom");
    assert_eq!(remove_line_item_for_mod(&*d, 1), Err(SIMULATOR_LINE));
    assert_eq!(remove_line_item_for_mod(&*d, 2), Err(SIMULATOR_LINE));
    assert_eq!(remove_line_item_for_mod(&*d, 77), Ok(false));
    let mut left = Vec::new();
    d.get_all_line_items(&mut left);
    assert_eq!(left.iter().map(|l| l.get_id()).collect::<Vec<_>>(), [1, 2]);
}
