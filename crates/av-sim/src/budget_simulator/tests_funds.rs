//! Budget simulator behaviour a player sees: the treasury, tax rates, bonds, departments and budget groups.
use super::*;
use av_testkit::{FakeCity, FakeSimulator, World};

fn sim_on_bus() -> (World, Rc<BudgetSimulator>) {
    let sim = BudgetSimulator::new();
    let w = World::builder().bus().budget_sim(sim.clone()).build();
    *sim.ms2.borrow_mut() = Some(w.ms2());
    (w, sim)
}

fn count(w: &World, id: u32) -> usize {
    w.sent().iter().filter(|m| m.id == id).count()
}

fn bond_sim() -> Rc<BudgetSimulator> {
    let sim = BudgetSimulator::new();
    sim.set_bond_increment(1000);
    sim.set_current_bond_limit(10_000);
    sim.set_current_max_outstanding_bonds_limit(5);
    sim.set_bond_annual_interest(0.085);
    sim.set_loan_time_in_months(120);
    sim
}

/// Behaviour: setting the treasury stores it and announces the change once; setting the same value again is silent.
/// Why: the original `SetTotalFunds` returns early when the value is unchanged, otherwise stores it and posts the funds-changed message.
#[test]
fn set_total_funds_posts_only_on_change() {
    let (w, sim) = sim_on_bus();
    sim.set_total_funds(5000);
    sim.set_total_funds(5000);
    assert_eq!(sim.get_total_funds(), 5000);
    assert_eq!(sim.total_funds_copy(), 5000);
    assert_eq!(count(&w, MSG_FUNDS_CHANGED), 1);
}

/// Behaviour: a deposit adds to the treasury and announces it.
/// Why: the original `DepositFunds` adds a positive amount and posts the funds-changed message.
#[test]
fn deposit_adds_and_announces() {
    let (w, sim) = sim_on_bus();
    sim.set_total_funds(100);
    assert!(sim.deposit_funds(250));
    assert_eq!(sim.get_total_funds(), 350);
    assert_eq!(count(&w, MSG_FUNDS_CHANGED), 2);
}

/// Behaviour: depositing zero succeeds without changing anything or posting.
/// Why: the original returns true for a zero amount before touching the funds.
#[test]
fn deposit_zero_is_a_silent_success() {
    let (w, sim) = sim_on_bus();
    assert!(sim.deposit_funds(0));
    assert_eq!(sim.get_total_funds(), 0);
    assert_eq!(count(&w, MSG_FUNDS_CHANGED), 0);
}

/// Behaviour: a negative deposit is a withdrawal of the same size.
/// Why: the original forwards a negative deposit to `WithdrawFunds` with the amount negated.
#[test]
fn negative_deposit_withdraws() {
    let sim = BudgetSimulator::new();
    sim.set_total_funds(1000);
    assert!(sim.deposit_funds(-400));
    assert_eq!(sim.get_total_funds(), 600);
    assert!(!sim.deposit_funds(-601));
    assert_eq!(sim.get_total_funds(), 600);
}

/// Behaviour: the treasury never goes past the largest 64-bit amount; a huge deposit saturates.
/// Why: the original picks the maximum value when the funds plus the amount would overflow.
#[test]
fn deposit_saturates_at_the_maximum() {
    let sim = BudgetSimulator::new();
    sim.set_total_funds(i64::MAX - 10);
    assert!(sim.deposit_funds(1000));
    assert_eq!(sim.get_total_funds(), i64::MAX);
}

/// Behaviour: a deposit into a negative treasury is a plain sum.
/// Why: the original uses the plain sum whenever the current funds are negative, skipping the saturation check.
#[test]
fn deposit_into_debt_adds_plainly() {
    let sim = BudgetSimulator::new();
    sim.set_total_funds(-500);
    sim.deposit_funds(200);
    assert_eq!(sim.get_total_funds(), -300);
}

/// Behaviour: a withdrawal larger than the treasury is refused and nothing changes.
/// Why: the original returns false without storing when the funds are below the amount.
#[test]
fn withdraw_more_than_available_fails() {
    let (w, sim) = sim_on_bus();
    sim.set_total_funds(100);
    assert!(!sim.withdraw_funds(101));
    assert_eq!(sim.get_total_funds(), 100);
    assert_eq!(count(&w, MSG_FUNDS_CHANGED), 1);
}

/// Behaviour: withdrawing exactly the treasury leaves zero and succeeds.
/// Why: the original only refuses when the funds are strictly below the amount.
#[test]
fn withdraw_everything_succeeds() {
    let sim = BudgetSimulator::new();
    sim.set_total_funds(100);
    assert!(sim.withdraw_funds(100));
    assert_eq!(sim.get_total_funds(), 0);
    assert_eq!(sim.total_funds_copy(), 0);
}

/// Behaviour: withdrawing zero succeeds silently, and a negative withdrawal deposits.
/// Why: the original returns true for zero and forwards a negative amount to `DepositFunds` negated.
#[test]
fn withdraw_zero_and_negative() {
    let sim = BudgetSimulator::new();
    sim.set_total_funds(10);
    assert!(sim.withdraw_funds(0));
    assert!(sim.withdraw_funds(-90));
    assert_eq!(sim.get_total_funds(), 100);
}

/// Behaviour: a tax rate can be set and read for each of the 12 tax types.
/// Why: the original stores the rate in the per-type entry for indexes up to 11.
#[test]
fn tax_rates_round_trip_for_the_twelve_types() {
    let sim = BudgetSimulator::new();
    for t in 0..12i32 {
        sim.set_tax_rate(t, 5.0 + f32::from(u8::try_from(t).unwrap()));
    }
    for t in 0..12i32 {
        assert_eq!(sim.get_tax_rate(t), 5.0 + f32::from(u8::try_from(t).unwrap()));
    }
}

/// Behaviour: a tax type past 11 reads as zero and cannot be set.
/// Why: the original guards both the getter and the setter with "index at most 11".
#[test]
fn tax_type_past_eleven_is_ignored() {
    let sim = BudgetSimulator::new();
    sim.set_tax_rate(12, 9.0);
    sim.set_tax_rate(100, 9.0);
    assert_eq!(sim.get_tax_rate(12), 0.0);
    assert_eq!(sim.get_weighted_assessed_tax_value(12), 0);
    assert!(sim.st.borrow().taxes.iter().all(|t| t.rate == 0.0));
}

/// Behaviour: the weighted assessed value reads the entry's taxable value.
/// Why: the original returns the taxable value stored in the per-type entry.
#[test]
fn weighted_assessed_value_reads_the_entry() {
    let sim = BudgetSimulator::new();
    sim.st.borrow_mut().taxes[3].taxable_value = 123_456;
    assert_eq!(sim.get_weighted_assessed_tax_value(3), 123_456);
    assert_eq!(sim.get_weighted_assessed_tax_value(4), 0);
}

/// Behaviour: the tax income of a type is difficulty multiplier times rate times taxable value over 1200, truncated.
/// Why: the original computes that product in single precision and converts by truncation.
#[test]
fn tax_income_formula() {
    assert_eq!(tax_income_value(2.0, 10.0, 6000), 100);
    assert_eq!(tax_income_value(1.0, 1.0, 1199), 0);
    assert_eq!(tax_income_value(1.0, 9.0, 1200), 9);
    assert_eq!(tax_income_value(1.0, 0.0, 1_000_000), 0);
}

/// Behaviour: the tax income of one type reads the city's difficulty multiplier, the type's rate and its taxable value.
/// Why: the original GetTaxIncome(type) multiplies those three and divides by 1200.
#[test]
fn tax_income_by_type_uses_the_entry() {
    let sim = BudgetSimulator::new();
    *sim.city.borrow_mut() = Some(Rc::new(FakeCity::new()) as Rc<dyn CityInterface>);
    sim.st.borrow_mut().tax_multipliers = vec![2.0];
    sim.set_tax_rate(2, 10.0);
    sim.st.borrow_mut().taxes[2].taxable_value = 6000;
    assert_eq!(sim.get_tax_income_by_type(2), 100);
    assert_eq!(sim.get_tax_income_by_type(1), 0);
}

/// Behaviour: the borrowing limit is the bond limit times the number of bonds allowed at once.
/// Why: the original multiplies the two stored limits.
#[test]
fn borrowing_limit_is_bond_limit_times_count() {
    let sim = bond_sim();
    assert_eq!(sim.get_current_borrowing_limit(), 50_000);
    assert_eq!(sim.get_current_bond_limit(), 10_000);
    assert_eq!(sim.get_current_max_outstanding_bonds_limit(), 5);
}

/// Behaviour: a loan of 100000 over 120 months at 8.5% costs 1239 a month.
/// Why: the original uses the amortisation formula amount*r / (1 - (1+r)^-months) with r = annual/12, truncated.
#[test]
fn monthly_payment_uses_the_amortisation_formula() {
    let sim = bond_sim();
    assert_eq!(sim.get_monthly_payment_for_loan(100_000), 1239);
    sim.set_bond_annual_interest(0.12);
    sim.set_loan_time_in_months(12);
    assert_eq!(sim.get_monthly_payment_for_loan(1000), 88);
    sim.set_bond_annual_interest(0.06);
    sim.set_loan_time_in_months(60);
    assert_eq!(sim.get_monthly_payment_for_loan(50_000), 966);
}

/// Behaviour: the full cost of a loan is the monthly payment times the number of months.
/// Why: the original multiplies the truncated monthly payment by the loan time.
#[test]
fn full_cost_is_payment_times_months() {
    let sim = bond_sim();
    assert_eq!(sim.get_full_cost_of_loan(100_000), 1239 * 120);
    sim.set_loan_time_in_months(12);
    sim.set_bond_annual_interest(0.12);
    assert_eq!(sim.get_full_cost_of_loan(1000), 88 * 12);
}

/// Behaviour: total monthly bond payments sum the payment of every bond.
/// Why: the original walks the bond list adding each bond's monthly payment.
#[test]
fn bond_payments_sum_over_bonds() {
    let sim = bond_sim();
    assert_eq!(sim.get_total_monthly_bond_payments(), 0);
    for p in [100, 250] {
        sim.st.borrow_mut().bonds.push(Bond { monthly_payment: p, ..Default::default() });
    }
    assert_eq!(sim.get_total_monthly_bond_payments(), 350);
}

/// Behaviour: asking for no bond is refused.
/// Why: the original returns false when the requested amount is zero.
#[test]
fn issuing_a_zero_bond_is_refused() {
    let sim = bond_sim();
    assert!(!sim.issue_bond(0));
    assert_eq!(sim.get_total_borrowed(), 0);
}

/// Behaviour: no new bond is allowed once the maximum number is outstanding.
/// Why: the original refuses when the outstanding count has reached the maximum.
#[test]
fn issuing_past_the_bond_count_is_refused() {
    let sim = bond_sim();
    sim.set_outstanding_bonds(5);
    assert!(!sim.issue_bond(1000));
    assert_eq!(sim.get_total_funds(), 0);
    assert!(sim.st.borrow().bonds.is_empty());
}

/// Behaviour: a bond bigger than the per-bond limit is refused with the treasury untouched.
/// Why: the original compares the rounded amount with the current bond limit and returns false.
#[test]
fn issuing_over_the_bond_limit_is_refused() {
    let sim = bond_sim();
    assert!(!sim.issue_bond(20_000));
    assert_eq!((sim.get_total_borrowed(), sim.get_total_funds()), (0, 0));
}

/// Behaviour: a bond that would take the total borrowed past the borrowing limit is refused.
/// Why: the original checks total borrowed plus the amount against bond limit times bond count.
#[test]
fn issuing_over_the_borrowing_limit_is_refused() {
    let sim = bond_sim();
    sim.set_total_borrowed(45_000);
    assert!(!sim.issue_bond(10_000));
    assert_eq!(sim.get_total_borrowed(), 45_000);
}

/// A world with the message bus, the budget simulator wired as a bond simulator and the calendar at `year`/`month`.
fn bond_world(year: i32, month: i32) -> (World, Rc<BudgetSimulator>) {
    let sim = bond_sim();
    let clock = FakeSimulator::new().with_year(year).rc();
    clock.month.set(month);
    let w = World::builder().bus().budget_sim(sim.clone()).simulator(clock).build();
    *sim.ms2.borrow_mut() = Some(w.ms2());
    (w, sim)
}

/// Behaviour: a bond request between two increments is rounded DOWN to the lower increment; the bond stores the full cost, the monthly payment and the maturity, and the treasury gets the rounded amount.
/// Why: the original `IssueBond` divides the request by the bond increment and multiplies back (2500 / 1000 * 1000 = 2000), then stores amount, full cost (monthly payment times the term), the monthly payment (amortisation of 2000 at 8.5%/12 over 120 months truncates to 24) and maturity = today plus the term (March 2005 + 10 years = March 2015).
#[test]
fn issuing_between_increments_rounds_down_and_stores_the_bond() {
    let (w, sim) = bond_world(2005, 3);
    assert!(sim.issue_bond(2500));
    let expected = Bond {
        due_month: 3,
        due_year: 2015,
        amount: 2000,
        full_cost: 2880,
        remaining_cost: 2880,
        total_paid: 0,
        monthly_payment: 24,
        balance: 2000,
    };
    assert_eq!(sim.st.borrow().bonds, vec![expected]);
    assert_eq!(sim.get_total_funds(), 2000);
    assert_eq!(sim.get_total_borrowed(), 2000);
    assert_eq!(sim.outstanding_bonds(), 1);
    assert_eq!(sim.get_total_monthly_bond_payments(), 24);
    assert_eq!(count(&w, BOND_MSG_ISSUED), 1);
    assert_eq!(count(&w, MSG_FUNDS_CHANGED), 1);
}

/// Behaviour: a request below one increment becomes exactly one increment.
/// Why: the original multiplies the rounded quotient (0) by the increment and, when that product is zero, uses the increment itself; 1000 at 8.5% over 120 months pays 12 a month, 1440 in total.
#[test]
fn issuing_below_one_increment_gives_one_increment() {
    let (_w, sim) = bond_world(2005, 3);
    assert!(sim.issue_bond(999));
    let b = sim.st.borrow().bonds[0];
    assert_eq!((b.amount, b.balance, b.monthly_payment, b.full_cost), (1000, 1000, 12, 1440));
    assert_eq!(sim.get_total_funds(), 1000);
    assert_eq!(sim.get_total_borrowed(), 1000);
}

/// Behaviour: a request exactly on an increment is issued unchanged, and one exactly at the bond limit is accepted.
/// Why: the original refuses only when the rounded amount is greater than the current bond limit; 10000 at 8.5% over 120 months pays 123 a month (14760 in total).
#[test]
fn issuing_exactly_at_the_limit_is_accepted() {
    let (_w, sim) = bond_world(2005, 3);
    assert!(sim.issue_bond(10_000));
    let b = sim.st.borrow().bonds[0];
    assert_eq!((b.amount, b.monthly_payment, b.full_cost), (10_000, 123, 14_760));
}

/// Behaviour: a maturity that passes a year end rolls into the next calendar year(s).
/// Why: the original adds the whole years of the term to the year and the leftover months to the month; when the month goes past 12 it subtracts 12 and adds one more year. An 18-month bond issued in September 2005 is due in March 2007 (monthly payment of 3000 over 18 months is 178, total 3204).
#[test]
fn issuing_wraps_the_due_date_across_a_year() {
    let (_w, sim) = bond_world(2005, 9);
    sim.set_loan_time_in_months(18);
    assert!(sim.issue_bond(3000));
    let b = sim.st.borrow().bonds[0];
    assert_eq!((b.due_month, b.due_year), (3, 2007));
    assert_eq!((b.monthly_payment, b.full_cost), (178, 3204));
}

/// Behaviour: a maturity landing exactly on December does not wrap.
/// Why: the original wraps only when the month sum is greater than 12, so month 12 stays December of the same target year.
#[test]
fn issuing_into_december_does_not_wrap() {
    let (_w, sim) = bond_world(2005, 6);
    sim.set_loan_time_in_months(6);
    assert!(sim.issue_bond(1000));
    let b = sim.st.borrow().bonds[0];
    assert_eq!((b.due_month, b.due_year), (12, 2005));
}

/// Behaviour: creating a department twice gives the same department and registers it in its group.
/// Why: the original returns the existing department for a known id, otherwise creates it, sets its id and adds it to the group.
#[test]
fn creating_a_department_is_idempotent() {
    let (_w, sim) = sim_on_bus();
    let a = sim.create_department_budget(3, 8).unwrap();
    let b = sim.create_department_budget(3, 9).unwrap();
    assert!(Rc::ptr_eq(&a, &b));
    assert_eq!(a.get_department_id(), 3);
    assert_eq!(a.get_budget_group(), 8);
    assert_eq!(a.get_funding_percentage().0, 1.0);
    let mut in_group = Vec::new();
    sim.get_department_budgets_in_group(8, &mut in_group);
    assert_eq!(in_group.len(), 1);
}

/// Behaviour: an unknown department id gives nothing.
/// Why: the original looks the id up in its map and returns null when absent.
#[test]
fn unknown_department_is_none() {
    let (_w, sim) = sim_on_bus();
    assert!(sim.get_department_budget(42).is_none());
    assert!(!sim.remove_department_budget(42));
}

/// Behaviour: removing a department drops it from the list and from its group.
/// Why: the original erases the id from the group's set, then from the map, and returns true.
#[test]
fn removing_a_department_leaves_its_group() {
    let (_w, sim) = sim_on_bus();
    sim.create_department_budget(3, 8).unwrap();
    sim.create_department_budget(4, 8).unwrap();
    assert!(sim.remove_department_budget(3));
    assert!(sim.get_department_budget(3).is_none());
    let mut in_group = Vec::new();
    sim.get_department_budgets_in_group(8, &mut in_group);
    let ids: Vec<i32> = in_group.iter().map(|d| d.get_department_id()).collect();
    assert_eq!(ids, [4]);
}

/// Behaviour: the departments of an unknown group are an empty list and the output is cleared.
/// Why: the original clears the caller's vector and returns when the group does not exist.
#[test]
fn unknown_group_lists_no_departments() {
    let (_w, sim) = sim_on_bus();
    let mut out = vec![sim.create_department_budget(1, 1).unwrap()];
    sim.get_department_budgets_in_group(99, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: departments are found by the start of their name, ignoring case, in id order.
/// Why: the original lowercases both texts and returns the first department whose name starts with the search text; an empty text matches the first.
#[test]
fn departments_are_found_by_name_prefix() {
    let (_w, sim) = sim_on_bus();
    for (id, name) in [(1, "Police"), (2, "Power"), (3, "Fire")] {
        let d = sim.create_department_budget(id, 0).unwrap();
        let c = DepartmentBudget::concrete_of(&d).unwrap();
        c.name.borrow_mut().copy_from(&EngineString::from_str(name));
    }
    let find = |s: &str| sim.get_department_budget_by_name(&EngineString::from_str(s)).map(|d| d.get_department_id());
    assert_eq!(find("PO"), Some(1));
    assert_eq!(find("pow"), Some(2));
    assert_eq!(find("fire"), Some(3));
    assert_eq!(find("water"), None);
    assert_eq!(find(""), Some(1));
}

/// Behaviour: naming a group creates it and the group list comes back in id order with its name.
/// Why: the original `SetGroupName` creates a missing group and copies the text; `GetAllGroups` walks the ordered map.
#[test]
fn group_names_and_listing() {
    let (_w, sim) = sim_on_bus();
    sim.set_group_name(7, &mut EngineString::from_str("Safety"));
    sim.set_group_name(2, &mut EngineString::from_str("Utilities"));
    let mut groups = Vec::new();
    sim.get_all_groups(&mut groups);
    let seen: Vec<(u32, String)> = groups.iter().map(|g| (g.id, g.name.as_str().to_string())).collect();
    assert_eq!(seen, [(2, "Utilities".to_string()), (7, "Safety".to_string())]);
}

/// Behaviour: a group's expense total follows its departments and the change is announced once.
/// Why: the original recomputes the group's sums when needed funding changes and posts the group-changed message only when a total differs.
#[test]
fn group_totals_follow_department_expenses() {
    let (w, sim) = sim_on_bus();
    let d = sim.create_department_budget(1, 4).unwrap();
    let li = d.create_line_item(1, false).unwrap();
    li.set_full_expenses(100);
    let mut groups = Vec::new();
    sim.get_all_groups(&mut groups);
    assert_eq!((groups[0].id, groups[0].total_expenses, groups[0].total_income), (4, 100, 0));
    assert_eq!(count(&w, MSG_BUDGET_GROUP_CHANGED), 1);
    li.set_full_expenses(100);
    assert_eq!(count(&w, MSG_BUDGET_GROUP_CHANGED), 1);
}

/// Behaviour: a group change notification for a group that does not exist does nothing.
/// Why: the original looks the group up and returns when it is missing.
#[test]
fn missing_group_change_is_silent() {
    let (w, sim) = sim_on_bus();
    sim.do_budget_group_changed(55);
    assert_eq!(count(&w, MSG_BUDGET_GROUP_CHANGED), 0);
}

/// Behaviour: the yearly and monthly totals set by the monthly update read back unchanged.
/// Why: the original setters and yearly getters store and return the fields as they are.
#[test]
fn stored_totals_read_back() {
    let sim = BudgetSimulator::new();
    sim.set_total_yearly_income(1234);
    sim.set_total_yearly_expense(-5);
    assert_eq!(sim.get_total_yearly_income(), 1234);
    assert_eq!(sim.get_total_yearly_expense(), -5);
    assert_eq!(sim.get_tax_income(), 0);
    assert_eq!((sim.get_ytd_income(), sim.get_ytd_expenses()), (0, 0));
}
