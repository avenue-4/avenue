//! `DoMonthlySimulation`: the income and expense lines, bond interest and payoff, the January reset of the
//! year-to-date values and the funds-below-minimum message.
use super::tests_compute_tax::{LandValue, Lot, Lots};
use super::*;
use crate::safe_list::SafeList;
use av_testkit::api::{
    FakeHistoryWarehouseInterface, FakeNeighborsSimulatorInterface, FakeOrdinanceSimulatorInterface,
};
use av_testkit::{FakeCity, FakeSimulator, World};
use framework::libcxx::ByAddress;

/// Ordinance income and expense of the month, as the ordinance simulator reports them.
#[derive(Default)]
struct Ordinances {
    income: Cell<i64>,
    expense: Cell<i64>,
}
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_ordinance_monthly_income(&self) -> i64 {
        self.income.get()
    }
    fn get_ordinance_monthly_expense(&self) -> i64 {
        self.expense.get()
    }
}

/// Neighbor deal income and expense of the month.
#[derive(Default)]
struct Neighbors {
    income: Cell<i64>,
    expense: Cell<i64>,
}
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_total_monthly_neighbor_deal_income(&self) -> i64 {
        self.income.get()
    }
    fn get_total_monthly_neighbor_deal_expense(&self) -> i64 {
        self.expense.get()
    }
}

/// Keeps every recorded history value in order, and its day number (the simulator's date) for `history_values`.
#[derive(Default)]
struct History {
    recorded: RefCell<Vec<(u32, i32)>>,
    dated: RefCell<Vec<(u32, i32, u32)>>,
}
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, history_key: u32, recorded_value: i32) {
        self.recorded.borrow_mut().push((history_key, recorded_value));
        let (mut y, mut m, mut d) = (0, 0, 0);
        ctx().simulator().get_sim_date_fields(Some(&mut y), Some(&mut m), Some(&mut d), None, None);
        let day = framework::date::JulianDate::to_jday(m.cast_unsigned(), d.cast_unsigned(), y.cast_unsigned());
        self.dated.borrow_mut().push((history_key, recorded_value, day));
    }
    fn history_values(&self, history_id: u32, from: u32, to: u32) -> Vec<i32> {
        let dated = self.dated.borrow();
        dated.iter().filter(|&&(k, _, d)| k == history_id && (from..=to).contains(&d)).map(|&(_, v, _)| v).collect()
    }
}

struct Env {
    w: World,
    sim: Rc<BudgetSimulator>,
    clock: Rc<FakeSimulator>,
    ord: Rc<Ordinances>,
    nb: Rc<Neighbors>,
    hist: Rc<History>,
}

impl Env {
    /// A city without lots, so the tax is zero.
    fn new() -> Env {
        Env::with_lots(SafeList::new())
    }
    fn with_lots(lots: SafeList<ByAddress<Rc<dyn LotInterface>>>) -> Env {
        let sim = BudgetSimulator::new();
        let clock = FakeSimulator::new().rc();
        let ord = Rc::new(Ordinances::default());
        let nb = Rc::new(Neighbors::default());
        let hist = Rc::new(History::default());
        let w = World::builder()
            .bus()
            .budget_sim(sim.clone())
            .simulator(clock.clone())
            .ordinance_sim(ord.clone())
            .neighbors_sim(nb.clone())
            .history_warehouse(hist.clone())
            .lot_manager(Rc::new(Lots(lots)))
            .land_value_sim(Rc::new(LandValue))
            .build();
        *sim.ms2.borrow_mut() = Some(w.ms2());
        *sim.ordinance_sim.borrow_mut() = Some(ord.clone());
        sim.set_min_allowable_funds(-100_000);
        // The tunables' default interest (read_simulator_tunable_values), as a city with no tunables exemplar has.
        sim.set_bond_annual_interest(0.085);
        Env { w, sim, clock, ord, nb, hist }
    }
    fn funds(&self, v: i64) {
        self.sim.set_total_funds(v);
        self.sim.set_total_funds_copy(v);
    }
    fn run(&self, year: i32, month: i32) {
        self.clock.year.set(year);
        self.clock.month.set(month);
        self.sim.do_monthly_simulation();
    }
    fn count(&self, id: u32) -> usize {
        self.w.sent().iter().filter(|m| m.id == id).count()
    }
}

fn bond(due_month: i32, due_year: i32, balance: i64, monthly_payment: i64) -> Bond {
    Bond {
        due_month,
        due_year,
        amount: balance,
        full_cost: monthly_payment * 120,
        remaining_cost: monthly_payment * 120,
        total_paid: 0,
        monthly_payment,
        balance,
    }
}

fn with_bond(e: &Env, b: Bond) {
    e.sim.st.borrow_mut().bonds.push(b);
    e.sim.set_outstanding_bonds(1);
    e.sim.set_total_borrowed(b.amount);
}

/// Behaviour: the month starts from the funds copy, not from a stale funds field.
/// Why: the original begins `DoMonthlySimulation` by copying the stored funds copy over the funds field when they differ.
#[test]
fn the_month_starts_from_the_funds_copy() {
    let e = Env::new();
    e.sim.set_total_funds(5);
    e.sim.set_total_funds_copy(10_000);
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), 10_000);
}

/// Behaviour: income lines (ordinances, neighbor deals) and expense lines are applied to the funds, the month totals, the year-to-date totals, the per-month history slot of the previous month, and the three recorded histories.
/// Why: the original adds tax + ordinance income + neighbor income to income, ordinance + neighbor expense to expense, sets funds to funds + income - expense, stores the ordinance lines in the slot of the previous month (May -> index 3), and records income, expense and funds/1000.
#[test]
fn income_and_expense_lines_move_the_funds() {
    let e = Env::new();
    e.funds(12_000);
    e.ord.income.set(500);
    e.nb.income.set(70);
    e.ord.expense.set(200);
    e.nb.expense.set(30);
    e.run(2005, 5);
    let s = &e.sim;
    assert_eq!(s.get_total_funds(), 12_340);
    assert_eq!(s.total_funds_copy(), 12_340);
    assert_eq!((s.total_monthly_income(), s.total_monthly_expense()), (570, 230));
    assert_eq!((s.ytd_income(), s.ytd_expenses()), (570, 230));
    assert_eq!((s.ordinance_income_ytd(), s.ordinance_expense_ytd()), (500, 200));
    assert_eq!(s.st.borrow().income_history[3], 500);
    assert_eq!(s.st.borrow().expense_history[3], 200);
    assert_eq!(
        *e.hist.recorded.borrow(),
        vec![(HISTORY_MONTHLY_INCOME, 570), (HISTORY_MONTHLY_EXPENSE, 230), (HISTORY_TOTAL_FUNDS, 12)]
    );
    assert_eq!(e.count(MSG_FUNDS_BELOW_MINIMUM), 0);
}

/// Behaviour: a taxed lot and a department line enter the month: the tax goes to the tax income and its year-to-date, the line's income to the income, its current expense (900: full 1000 at funding 0.9) to the expense and to the department's total spending; the yearly estimates are the month's totals times the months left plus the year to date.
/// Why: the original adds `ComputeTax` (this lot: 1.0 * 12 * 6000 / 1200 = 60) to the tax year-to-date and stores it as the tax income, adds each department's total income to the income, recalculates each department's line items, then adds its total expenses to the expense and to its total spending. The line's current expense is `(long)(1000.0f * 0.9f + 0.5f)` = 900 from `SetFundingPercentage`, and the recalculation keeps it (90% actual against 90% set). `GetEstExpenses` is `GetTotalMonthlyExpense() * (13 - month) + GetYTDExpenses()`, `GetEstIncome` the same with `GetTotalMonthlyIncome()`, whose tax part is the per-type `GetTaxIncome(i)` sum (60 for type 11).
#[test]
fn a_taxed_lot_and_a_department_line_enter_the_month() {
    let lots = SafeList::new();
    lots.push_back_node(ByAddress(Rc::new(Lot { purpose: 8, wealth: 1 }) as Rc<dyn LotInterface>));
    let e = Env::with_lots(lots);
    let s = &e.sim;
    *s.city.borrow_mut() = Some(Rc::new(FakeCity::new()) as Rc<dyn CityInterface>);
    s.st.borrow_mut().vector_858 = vec![100.0];
    s.st.borrow_mut().tax_multipliers = vec![1.0];
    for ty in 0..12 {
        BudgetSimulatorInterface::set_tax_rate(&**s, ty, 12.0);
    }
    let dept = s.create_department_budget(3, 8).unwrap();
    let line = dept.create_line_item(1, false).unwrap();
    line.set_full_expenses(1000);
    line.set_income(25);
    dept.set_funding_percentage(&Percentage(0.9), 0);
    assert_eq!(line.get_current_expenses(), 900);
    e.funds(12_000);
    e.ord.income.set(500);
    e.nb.income.set(70);
    e.ord.expense.set(200);
    e.nb.expense.set(30);
    e.run(2005, 5);
    assert_eq!((s.tax_income(), s.tax_ytd()), (60, 60));
    // Income: neighbors 70 + ordinances 500 + tax 60 + the line's 25; expense: neighbors 30 + ordinances 200 + 900.
    assert_eq!((s.total_monthly_income(), s.total_monthly_expense()), (655, 1130));
    assert_eq!((s.ytd_income(), s.ytd_expenses()), (655, 1130));
    assert_eq!(s.get_total_funds(), 12_000 + 655 - 1130);
    assert_eq!((line.get_current_expenses(), dept.get_total_spending()), (900, 900));
    assert_eq!(
        *e.hist.recorded.borrow(),
        vec![(HISTORY_MONTHLY_INCOME, 655), (HISTORY_MONTHLY_EXPENSE, 1130), (HISTORY_TOTAL_FUNDS, 11)]
    );
    assert_eq!(s.get_est_expenses(), 1130 * (13 - 5) + 1130);
    assert_eq!(s.get_est_income(), 655 * (13 - 5) + 655);
}

/// Behaviour: a month that loses money lowers the funds, and the recorded funds history truncates toward zero.
/// Why: the original sets funds to funds + income - expense and records the signed 64-bit division by 1000 (-1500 / 1000 = -1).
#[test]
fn an_expensive_month_lowers_the_funds() {
    let e = Env::new();
    e.funds(500);
    e.ord.expense.set(2000);
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), -1500);
    assert_eq!(e.hist.recorded.borrow()[2], (HISTORY_TOTAL_FUNDS, -1));
}

/// Behaviour: over two months a bond pays its monthly payment, its remaining cost falls and its balance grows by the interest and shrinks by the payment; the interest is the annual rate over 12 times the balance, in single precision, truncated.
/// Why: the original subtracts the payment from the remaining cost, adds it to the total paid and to the year's bond payments and to the month's expense, then sets the balance to balance + trunc(0.085f / 12.0f * balance) - payment (5000: 35 interest -> 4974; 4974: 35 -> 4948).
#[test]
fn a_bond_accrues_interest_and_balance_over_two_months() {
    let e = Env::new();
    e.funds(100_000);
    with_bond(&e, bond(12, 2010, 5000, 61));
    e.run(2005, 3);
    let b = e.sim.st.borrow().bonds[0];
    assert_eq!((b.balance, b.remaining_cost, b.total_paid), (4974, 7320 - 61, 61));
    assert_eq!(b.monthly_payment, 61);
    assert_eq!(e.sim.bond_payments_ytd(), 61);
    assert_eq!(e.sim.total_monthly_expense(), 61);
    assert_eq!(e.sim.get_total_funds(), 100_000 - 61);
    e.run(2005, 4);
    let b = e.sim.st.borrow().bonds[0];
    assert_eq!((b.balance, b.remaining_cost, b.total_paid), (4948, 7320 - 122, 122));
    assert_eq!(e.sim.bond_payments_ytd(), 122);
    assert_eq!(e.sim.get_total_funds(), 100_000 - 122);
    assert_eq!(e.sim.total_borrowed(), 5000);
    assert_eq!(e.count(BOND_MSG_PAID_OFF), 0);
}

/// Behaviour: the month before maturity the monthly payment becomes the whole balance, and in the due month that last payment is made, the bond disappears, the borrowed total drops by its amount and the paid-off message is posted.
/// Why: the original, when one month is left, sets the payment to the new balance; when no month is left it still charges the payment, subtracts the bond's amount from the borrowed total, deletes the bond, decrements the outstanding count and posts the paid-off bond message.
#[test]
fn the_last_payment_pays_the_bond_off() {
    let e = Env::new();
    e.funds(100_000);
    with_bond(&e, bond(6, 2005, 5000, 61));
    e.run(2005, 5);
    let b = e.sim.st.borrow().bonds[0];
    assert_eq!((b.balance, b.monthly_payment), (4974, 4974));
    assert_eq!(e.count(BOND_MSG_PAID_OFF), 0);
    e.run(2005, 6);
    assert!(e.sim.st.borrow().bonds.is_empty());
    assert_eq!(e.sim.total_borrowed(), 0);
    assert_eq!(e.sim.outstanding_bonds(), 0);
    assert_eq!(e.count(BOND_MSG_PAID_OFF), 1);
    assert_eq!(e.sim.total_monthly_expense(), 4974);
    assert_eq!(e.sim.bond_payments_ytd(), 61 + 4974);
    assert_eq!(e.sim.get_total_funds(), 100_000 - 61 - 4974);
}

/// Behaviour: a bond due in January is on its last month in December, and its payoff in January also resets the year's totals.
/// Why: the original counts months left as (due month - month) plus 12 when negative, and years left from the year difference minus one for that wrap; December 2005 against January 2006 is 1 month and 0 years left, so the last payment is set, and January 2006 is 0 and 0 so the bond is paid off.
#[test]
fn a_bond_due_in_january_wraps_the_year() {
    let e = Env::new();
    e.funds(100_000);
    with_bond(&e, bond(1, 2006, 5000, 61));
    e.run(2005, 12);
    let b = e.sim.st.borrow().bonds[0];
    assert_eq!((b.balance, b.monthly_payment), (4974, 4974));
    e.run(2006, 1);
    assert!(e.sim.st.borrow().bonds.is_empty());
    assert_eq!(e.count(BOND_MSG_PAID_OFF), 1);
    assert_eq!(e.sim.get_total_funds(), 100_000 - 61 - 4974);
    assert_eq!(e.sim.bond_payments_ytd(), 0);
}

/// Behaviour: a bond with years left is not paid off even when the months match.
/// Why: the original pays off only when both the months left and the years left are zero.
#[test]
fn a_bond_with_years_left_stays() {
    let e = Env::new();
    e.funds(100_000);
    with_bond(&e, bond(6, 2006, 5000, 61));
    e.run(2005, 6);
    assert_eq!(e.sim.st.borrow().bonds.len(), 1);
    assert_eq!(e.count(BOND_MSG_PAID_OFF), 0);
    assert_eq!(e.sim.st.borrow().bonds[0].monthly_payment, 61);
}

/// Behaviour: in January every year-to-date value is zeroed after the month is counted, while the month totals and the history slot 11 keep the month's values; in any other month (December included) the year-to-date values keep accumulating.
/// Why: the original runs the reset only when the previous-month index is 11 (month 1 and month 0), after recording the month, and clears the taxes, income, expenses, ordinance lines, the other yearly accumulators and the year's bond payments.
#[test]
fn january_resets_the_year_to_date_values() {
    let e = Env::new();
    e.funds(1000);
    let s = &e.sim;
    s.set_tax_ytd(7);
    s.set_ytd_income(100);
    s.set_ytd_expenses(90);
    s.set_ordinance_income_ytd(5);
    s.set_ordinance_expense_ytd(6);
    s.set_bond_payments_ytd(8);
    s.set_yearly_accum_790(1);
    s.set_yearly_accum_798(1);
    s.set_yearly_accum_7a0(1);
    s.set_yearly_accum_7a8(1);
    s.set_yearly_accum_7b0(1);
    e.ord.income.set(50);
    e.ord.expense.set(20);
    e.run(2005, 12);
    assert_eq!((s.ytd_income(), s.ytd_expenses()), (150, 110));
    assert_eq!((s.ordinance_income_ytd(), s.ordinance_expense_ytd()), (55, 26));
    assert_eq!(s.bond_payments_ytd(), 8);
    assert_eq!(s.st.borrow().income_history[10], 50);
    e.run(2006, 1);
    assert_eq!(s.st.borrow().income_history[11], 50);
    assert_eq!(s.st.borrow().expense_history[11], 20);
    assert_eq!((s.total_monthly_income(), s.total_monthly_expense()), (50, 20));
    let zeroed = [
        s.tax_ytd(),
        s.ytd_income(),
        s.ytd_expenses(),
        s.ordinance_income_ytd(),
        s.ordinance_expense_ytd(),
        s.bond_payments_ytd(),
        s.yearly_accum_790(),
        s.yearly_accum_798(),
        s.yearly_accum_7a0(),
        s.yearly_accum_7a8(),
        s.yearly_accum_7b0(),
    ];
    assert_eq!(zeroed, [0; 11]);
    assert_eq!(s.get_total_funds(), 1000 + 30 + 30);
}

/// Behaviour: when the funds end the month at or below the minimum allowed, the funds-below-minimum message is posted; one above the minimum posts nothing.
/// Why: the original posts that message when the funds are not greater than the minimum (the comparison is "greater than" to stay silent).
#[test]
fn funds_at_the_minimum_post_the_warning() {
    let e = Env::new();
    e.sim.set_min_allowable_funds(-100);
    e.funds(0);
    e.ord.expense.set(99);
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), -99);
    assert_eq!(e.count(MSG_FUNDS_BELOW_MINIMUM), 0);
    e.funds(0);
    e.ord.expense.set(100);
    e.run(2005, 6);
    assert_eq!(e.sim.get_total_funds(), -100);
    assert_eq!(e.count(MSG_FUNDS_BELOW_MINIMUM), 1);
}
