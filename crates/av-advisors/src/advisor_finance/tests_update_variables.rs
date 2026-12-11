//! The globals the finance advisor publishes for the advice triggers, against the original's
//! `AdvisorFinance::update_variables`: which budget and neighbour figure feeds each name, in which order, and how
//! each number is converted to the double the scripts read.
use super::*;
use av_testkit::World;
use av_testkit::advisors::FakeAdvisorSystem;

/// A budget simulator whose figures are all different, so a global fed by the wrong getter shows.
struct Budget;
impl framework::Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_total_funds(&self) -> i64 {
        1_000_001
    }
    fn get_total_monthly_income(&self) -> i64 {
        2_002
    }
    fn get_total_monthly_expense(&self) -> i64 {
        -3_003
    }
    fn get_tax_rate(&self, i: i32) -> f32 {
        // 0.5, 1.5, ... so each slot is told apart; a non-representable fraction checks the float widening.
        0.1f32 + i.to_f32_lossy()
    }
    fn get_tax_income(&self) -> i64 {
        4_004
    }
    fn get_total_borrowed(&self) -> i64 {
        5_005
    }
    fn get_current_borrowing_limit(&self) -> i64 {
        6_006
    }
    fn get_total_monthly_bond_payments(&self) -> i64 {
        7_007
    }
}

struct Neighbors;
impl framework::Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_total_monthly_neighbor_deal_income(&self) -> i64 {
        8_008
    }
    fn get_total_monthly_neighbor_deal_expense(&self) -> i64 {
        9_009
    }
}

/// Behaviour: the finance advisor publishes, in this order, the funds, monthly income and expense, the twelve tax
/// rates (r low/med/high, cs low/med/high, co med/high, i resource/dirty/manufacturing/hightech), the tax income,
/// the borrowed total, the borrowing limit, the monthly bond payments and the neighbour deal income and expense.
/// Why: the original calls `SetGlobalValue` in exactly that order with the budget simulator's `GetTotalFunds`,
/// `GetTotalMonthlyIncome`, `GetTotalMonthlyExpense`, `GetTaxRate(0..11)`, `GetTaxIncome`, `GetTotalBorrowed`,
/// `GetCurrentBorrowingLimit`, `GetTotalMonthlyBondPayments` and the neighbours simulator's monthly deal income and
/// expense; the money figures are 64-bit integers converted to double, the tax rates floats widened to double.
#[test]
fn finance_globals_follow_the_originals_order_and_sources() {
    let sys = FakeAdvisorSystem::rc();
    let _w = World::builder()
        .advisor_system(sys.clone())
        .budget_sim(Rc::new(Budget))
        .neighbors_sim(Rc::new(Neighbors))
        .build();
    AdvisorFinance::new().update_variables();
    let mut want: Vec<(String, f64)> = vec![
        ("g_funds".into(), 1_000_001.0),
        ("g_income_monthly".into(), 2_002.0),
        ("g_expense_monthly".into(), -3_003.0),
    ];
    let rates = [
        "g_tax_rate_r_low",
        "g_tax_rate_r_med",
        "g_tax_rate_r_high",
        "g_tax_rate_cs_low",
        "g_tax_rate_cs_med",
        "g_tax_rate_cs_high",
        "g_tax_rate_co_med",
        "g_tax_rate_co_high",
        "g_tax_rate_i_resource",
        "g_tax_rate_i_dirty",
        "g_tax_rate_i_manufacturing",
        "g_tax_rate_i_hightech",
    ];
    for (i, name) in rates.iter().enumerate() {
        want.push(((*name).into(), f64::from(0.1f32 + i.trunc::<i32>().to_f32_lossy())));
    }
    want.extend([
        ("g_tax_income".into(), 4_004.0),
        ("g_borrowed".into(), 5_005.0),
        ("g_borrowing_limit".into(), 6_006.0),
        ("g_bond_payments_monthly".into(), 7_007.0),
        ("g_nd_income".into(), 8_008.0),
        ("g_nd_expense".into(), 9_009.0),
    ]);
    let got = sys.globals.borrow().clone();
    assert_eq!(got.len(), want.len(), "{got:?}");
    for ((gn, gv), (wn, wv)) in got.iter().zip(&want) {
        assert_eq!(gn, wn);
        assert_eq!(gv.to_bits(), wv.to_bits(), "{gn}: {gv} != {wv}");
    }
    // The float rate is widened, not rounded to a decimal: 0.1f32 is 0.10000000149011612 as a double.
    assert_eq!(sys.global("g_tax_rate_r_low"), Some(0.100_000_001_490_116_12));
}
