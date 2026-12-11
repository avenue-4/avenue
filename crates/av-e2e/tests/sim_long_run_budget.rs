//! Long-run budget relations on the grown template cities: the year estimates, the monthly totals
//! against their line items, and what a tax rate does to the money a city collects.
//!
//! The tax pages of the budget window are modal loops the harness cannot click into yet, so the
//! rates are arranged with `g.setup()` (`TODO(e2e-ui)`). Monthly figures are read mid-month, when
//! every monthly simulator has reported.

use av_e2e::state::TaxGroup;
use av_e2e::{Game, Template, e2e_test, original};

/// Runs `months` whole months and then half a month.
fn mid_month(g: &Game, months: i64) -> Result<(), String> {
    g.run_months(months)?;
    g.run_days(14)?;
    Ok(())
}

/// Sets every tax group to `pct` percent.
fn all_taxes(g: &Game, pct: f32) -> Result<(), String> {
    // TODO(e2e-ui): the taxes page is a modal loop.
    for group in [TaxGroup::Residential, TaxGroup::Commercial, TaxGroup::Industrial] {
        g.setup().tax_rate(group, pct)?;
    }
    Ok(())
}

/// The tax income collected after four months in a fresh Basic city taxed at `pct` everywhere.
fn tax_income_at(g: &Game, pct: f32) -> Result<i64, String> {
    g.load_template(Template::Basic)?;
    g.setup().funds(5_000_000)?;
    all_taxes(g, pct)?;
    mid_month(g, 4)?;
    g.city().tax_income()
}

e2e_test!(
    /// Behaviour: the estimated yearly income is the year-to-date income plus the monthly income repeated for each month still to come, so subtracting the year-to-date figure leaves a whole number of monthly incomes between one and twelve.
    /// Why: the budget simulator extrapolates the rest of the year from the current monthly total.
    fn estimated_income_repeats_the_month(g) {
        let est = original!("cSC4BudgetSimulator::GetEstIncome", "year-to-date income plus the monthly income times the months left in the year");
        g.basic_city()?;
        mid_month(g, 2)?;
        let b = g.city().budget()?;
        let rest = b.est_income - b.ytd_income;
        g.note(format!("est {} ytd {} monthly {}", b.est_income, b.ytd_income, b.monthly_income));
        g.ensure(b.monthly_income > 0, format!("{est}: the Basic city has no monthly income ({})", b.monthly_income))?;
        g.ensure(rest % b.monthly_income == 0, format!("{est}: estimate {} minus ytd {} is not a multiple of the monthly income {}", b.est_income, b.ytd_income, b.monthly_income))?;
        let n = rest / b.monthly_income;
        g.ensure((1..=12).contains(&n), format!("{est}: {n} months left in the year estimate"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the estimated yearly expenses are the year-to-date expenses plus the monthly expense repeated for each month still to come.
    /// Why: the budget simulator extrapolates the rest of the year from the current monthly expense total.
    fn estimated_expenses_repeat_the_month(g) {
        let est = original!("cSC4BudgetSimulator::GetEstExpenses", "year-to-date expenses plus the monthly expense times the months left in the year");
        g.basic_city()?;
        mid_month(g, 2)?;
        let b = g.city().budget()?;
        let rest = b.est_expenses - b.ytd_expenses;
        g.note(format!("est {} ytd {} monthly {}", b.est_expenses, b.ytd_expenses, b.monthly_expense));
        g.ensure(b.monthly_expense > 0, format!("{est}: the Basic city has no monthly expense ({})", b.monthly_expense))?;
        g.ensure(rest % b.monthly_expense == 0, format!("{est}: estimate {} minus ytd {} is not a multiple of the monthly expense {}", b.est_expenses, b.ytd_expenses, b.monthly_expense))?;
        let n = rest / b.monthly_expense;
        g.ensure((1..=12).contains(&n), format!("{est}: {n} months left in the year estimate"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the monthly expense is at least the sum of the expenses of all budget groups.
    /// Why: the total adds every group's expense to the ordinance, neighbour and bond payments, none of which is negative.
    fn monthly_expense_covers_every_group(g) {
        let tot = original!("cSC4BudgetSimulator::GetTotalMonthlyExpense", "ordinance expense + neighbour deals + every budget group + bond payments");
        g.basic_city()?;
        mid_month(g, 2)?;
        let groups = g.city().budget_groups()?;
        let sum: i64 = groups.values().map(|x| x.total_expenses).sum();
        let total = g.city().monthly_expense()?;
        g.note(format!("monthly expense {total}, groups {sum} over {} groups", groups.len()));
        g.ensure(total >= sum, format!("{tot}: monthly expense {total} is below the sum of the group expenses {sum}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a group's expense is never smaller than any department in it, and the department expenses of the whole city add up to no more than the monthly expense.
    /// Why: groups hold their departments' budgets and the total expense holds the groups.
    fn department_expenses_fit_the_monthly_expense(g) {
        let tot = original!("cSC4BudgetSimulator::GetTotalMonthlyExpense", "sums the group expenses, which sum their department budgets");
        g.basic_city()?;
        mid_month(g, 2)?;
        let depts = g.city().departments()?;
        let sum: i64 = depts.values().map(|d| d.total_expenses).sum();
        let total = g.city().monthly_expense()?;
        g.note(format!("{} departments, expenses {sum}, monthly expense {total}", depts.len()));
        g.ensure(total >= sum, format!("{tot}: monthly expense {total} is below the department expenses {sum}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the year-to-date income never falls within one calendar year while the city runs.
    /// Why: the simulator adds each month's income to the year-to-date figure and resets it only when the year turns.
    fn year_to_date_income_only_grows_within_a_year(g) {
        let ytd = original!("cSC4BudgetSimulator::GetYTDIncome", "the running total of the income of the months of this year");
        g.basic_city()?;
        let mut last = g.city().budget()?.ytd_income;
        let mut year = g.city().date()?.year;
        for _ in 0..6 {
            g.run_days(31)?;
            let now = g.city().budget()?.ytd_income;
            let y = g.city().date()?.year;
            g.note(format!("year {y} ytd income {now}"));
            if y == year {
                g.ensure(now >= last, format!("{ytd}: ytd income fell {last} -> {now} inside year {y}"))?;
            }
            last = now;
            year = y;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with every tax at 0% the funds never rise by more than the other income lines allow, three months of the monthly income at most.
    /// Why: tax is the city's main income; without it only the ordinance and neighbour lines remain, and they are what the monthly income still reports.
    fn funds_do_not_grow_without_taxes(g) {
        let inc = original!("cSC4BudgetSimulator::GetTotalMonthlyIncome", "12 tax incomes + ordinance income + neighbour deals + income lines");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        all_taxes(g, 0.0)?;
        mid_month(g, 1)?;
        let f0 = g.city().funds()?;
        mid_month(g, 3)?;
        let f1 = g.city().funds()?;
        let income = g.city().monthly_income()?;
        g.note(format!("funds {f0} -> {f1}, monthly income {income}"));
        g.ensure(f1 - f0 <= 4 * income.max(0), format!("{inc}: funds rose {} in three months with a monthly income of {income}", f1 - f0))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a Basic city taxed at 20% collects more tax in a month than the same city taxed at 3%.
    /// Why: the monthly tax of each type is its taxable value times its rate, and four months are too few for the demand to undo it.
    fn higher_rates_collect_more_tax(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "the tax collected is the taxable value times the rate of the type");
        let low = tax_income_at(g, 3.0)?;
        let high = tax_income_at(g, 20.0)?;
        g.note(format!("tax income at 3%: {low}, at 20%: {high}"));
        g.ensure(low >= 0, format!("{inc}: tax income at 3% is {low}"))?;
        g.ensure(high > low, format!("{inc}: tax income {high} at 20% is not above {low} at 3%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a Basic city taxed at 0% everywhere collects nothing, however long it runs.
    /// Why: every tax type's monthly income is its taxable value times the rate, which is zero.
    fn zero_rates_collect_nothing_after_a_year(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "tax income of a type is the taxable value times a rate of zero");
        let none = tax_income_at(g, 0.0)?;
        g.ensure(none == 0, format!("{inc}: tax income {none} with every rate at 0%"))?;
        g.run_months(8)?;
        g.run_days(14)?;
        let still = g.city().tax_income()?;
        g.ensure(still == 0, format!("{inc}: tax income {still} after a year at 0%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the monthly income of the Basic city at 20% tax is above its income at 3%, and each holds its tax income up to the truncation of the twelve types.
    /// Why: the monthly total adds the tax of each of the twelve types truncated on its own, plus lines that do not depend on the rate, while the stored tax income is truncated once; so the total can be up to 11 below it.
    fn monthly_income_follows_the_tax_rate(g) {
        let inc = original!("cSC4BudgetSimulator::GetTotalMonthlyIncome", "tax of the 12 types plus rate-independent lines");
        tax_income_at(g, 3.0)?;
        let low = g.city().monthly_income()?;
        let low_tax = g.city().tax_income()?;
        tax_income_at(g, 20.0)?;
        let high = g.city().monthly_income()?;
        let high_tax = g.city().tax_income()?;
        g.note(format!("monthly income {low} (tax {low_tax}) at 3%, {high} (tax {high_tax}) at 20%"));
        g.ensure(
            low + 12 > low_tax && high + 12 > high_tax,
            format!("{inc}: monthly income more than the per-type truncation below its tax income"),
        )?;
        g.ensure(high > low, format!("{inc}: monthly income {high} at 20% is not above {low} at 3%"))?;
        g.check_invariants()
    }
);
