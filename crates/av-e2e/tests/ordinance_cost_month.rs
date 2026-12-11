//! An ordinance that costs money, turned on in an empty city, is in the monthly ordinance expense
//! and the budget month takes it from the funds.
//!
//! The ordinances page (SubBudgetWindow) is a modal loop, so the step uses `g.setup()` and says
//! so with `TODO(e2e-ui)`, like tests/areas_budget.rs. Income ordinances are avoided (B0461).

use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::{Template, e2e_test, original};

e2e_test!(
    /// Smoke Detectors on in FlatEmpty (no population): the first month's ordinance expense is the
    /// enactment money plus the monthly money of the ordinances that are on, the next month's is
    /// the monthly money alone, and the first month's expense has left the funds by the end of the
    /// second month.
    fn ordinance_cost_is_charged_in_the_month(g) {
        let on = original!(
            "cISC4OrdinanceSimulator::SetOrdinanceOn",
            "turning an ordinance on records it as enacted so the monthly simulator counts it"
        );
        let exp = original!(
            "cISC4OrdinanceSimulator::GetOrdinanceMonthlyExpense",
            "the monthly expense is the sum of the on ordinances' GetMonthlyAdjustedIncome, a cost being negative"
        );
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let smoke = OrdinanceId::SMOKE_DETECTORS;
        // TODO(e2e-ui): the ordinances page is a modal loop (tests/areas_budget.rs); its accept
        // button calls SetOrdinanceOn.
        g.setup().ordinance_available(smoke, true)?;
        g.setup().ordinance_on(smoke, true)?;
        g.ensure(g.city().ordinance_is_on(smoke)?, format!("{on}: Smoke Detectors is not on"))?;

        // The expense and income are fields refreshed by the ordinance simulator's monthly step. The
        // simulator hands the month to its agents one at a time within a per-tick time budget, any
        // time before the next month starts, so every check is made in the middle of the month.
        let enactment = g.city().ordinance_enactment(smoke)?;
        let f0 = g.funds()?;
        g.run_months(1)?;
        g.run_days(14)?;
        let f1 = g.funds()?;
        let sum1 = monthly_sum(g)?;
        let (expense1, income1) = (g.city().ordinance_monthly_expense()?, g.city().ordinance_monthly_income()?);
        g.note(format!("month 1 ({:?}): enactment {enactment}, monthly money {sum1}, expense {expense1}, income {income1}, funds {f0} -> {f1}", g.date()?));
        g.ensure(g.city().ordinance_is_on(smoke)?, format!("{on}: Smoke Detectors is no longer on after a month"))?;
        // The month the ordinance is turned on also books its one-time enactment money: the monthly
        // step first turns the pending amount into income or expense, then adds every ordinance on.
        g.ensure(
            income1 - expense1 == sum1 + enactment,
            format!("{exp}: income {income1} minus expense {expense1} is not the ordinances' monthly money ({sum1}) plus the enactment ({enactment})"),
        )?;

        // The budget reads the ordinance expense in its own monthly step; whether that runs before or
        // after the ordinance simulator's step in the same month, the month-1 expense has left the
        // funds by the end of the second month (an empty city has no other money).
        g.run_months(1)?;
        g.run_days(14)?;
        let f2 = g.funds()?;
        let sum2 = monthly_sum(g)?;
        let (expense2, income2) = (g.city().ordinance_monthly_expense()?, g.city().ordinance_monthly_income()?);
        g.note(format!("month 2 ({:?}): monthly money {sum2}, expense {expense2}, income {income2}, funds {f1} -> {f2}", g.date()?));
        g.ensure(
            income2 - expense2 == sum2,
            format!("{exp}: in the second month income {income2} minus expense {expense2} is not the ordinances' monthly money ({sum2})"),
        )?;
        if expense1 > income1 {
            g.ensure(
                f0 - f2 >= expense1 - income1,
                format!("{exp}: funds dropped {} in two months, below the month-1 net expense {}", f0 - f2, expense1 - income1),
            )?;
        }
        g.check_invariants()
    }
);

/// The monthly money of every ordinance that is on.
fn monthly_sum(g: &av_e2e::Game) -> Result<i64, String> {
    let mut sum = 0i64;
    for o in g.city().ordinance_ids()? {
        if g.city().ordinance_is_on(o)? {
            sum += g.city().ordinance_monthly(o)?;
        }
    }
    Ok(sum)
}
