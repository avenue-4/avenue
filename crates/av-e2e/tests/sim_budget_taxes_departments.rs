//! Budget simulation: tax rates and tax income, department funding and expenses.
//!
//! The taxes and expense pages of the budget window are modal loops the harness cannot click into yet
//! (tests/areas_budget.rs), so the values are arranged with `g.setup()`, which calls the setters the
//! pages' accept buttons call (`TODO(e2e-ui)`). The monthly simulators run at some point during the
//! month, so every monthly figure is read in the middle of a month.

use av_e2e::state::budget::{TAX_TYPES, tax_types_of};
use av_e2e::state::{TaxGroup, Wealth};
use av_e2e::{Game, e2e_test, ids, original};

/// The police department's budget id.
const DEPT_POLICE: u32 = 0xa296_3983;

/// Runs `months` whole months and then half a month, so the monthly simulators have all run.
fn mid_month(g: &Game, months: i64) -> Result<(), String> {
    g.run_months(months)?;
    g.run_days(14)?;
    Ok(())
}

/// Places a police kiosk (a department line item) on the Basic city.
fn plop_kiosk(g: &Game) -> Result<(), String> {
    g.show_cells(10, 14, 24, 28)?;
    g.pick_item(ids::lot::POLICE_KIOSK)?;
    g.map_click(18, 21, av_e2e::Btn::Left)?;
    g.cancel()
}

/// The department's expenses after it has been funded at `fraction` for a month.
fn expenses_at(g: &Game, fraction: f32) -> Result<i64, String> {
    // TODO(e2e-ui): the expense sliders are in the budget window, a modal loop.
    g.setup().department_funding(DEPT_POLICE, fraction)?;
    mid_month(g, 1)?;
    Ok(g.city().department(DEPT_POLICE)?.total_expenses)
}

e2e_test!(
    /// Setting the commercial tax group to 11% reads back as 11% on every commercial type and leaves
    /// the residential and industrial rates as they were. Why: the budget simulator keeps one rate per
    /// tax type and the group setting only writes the types of that group.
    fn tax_group_rate_changes_only_its_own_types(g) {
        let rate = original!("cSC4BudgetSimulator::SetTaxRate", "stores the rate (in percent) of one tax type and leaves every other type alone");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let before = g.city().budget()?.tax_rates;
        // TODO(e2e-ui): the taxes page is a modal loop.
        g.setup().tax_rate(TaxGroup::Commercial, 11.0)?;
        let after = g.city().budget()?.tax_rates;
        for t in 0..TAX_TYPES {
            let commercial = tax_types_of(TaxGroup::Commercial).contains(&i32::try_from(t).unwrap_or(-1));
            if commercial {
                g.ensure((after[t] - 11.0).abs() < 1e-3, format!("{rate}: commercial type {t} reads {} after setting 11", after[t]))?;
            } else {
                g.ensure((after[t] - before[t]).abs() < 1e-3, format!("{rate}: type {t} changed {} -> {} when only commercial was set", before[t], after[t]))?;
            }
        }
        for w in Wealth::ALL {
            let r = g.city().tax_rate(TaxGroup::Commercial, w)?;
            g.ensure((r - 11.0).abs() < 1e-3, format!("{rate}: commercial {w:?} reads {r}"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// A tax type outside 0..=11 is refused and no rate changes. Why: the simulator keeps exactly
    /// twelve rates and ignores a type above 11.
    fn tax_type_out_of_range_changes_nothing(g) {
        let rate = original!("cSC4BudgetSimulator::SetTaxRate", "a tax type above 11 is ignored");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let before = g.city().budget()?.tax_rates;
        let refused = g.setup().tax_rate_type(12, 25.0).is_err();
        let after = g.city().budget()?.tax_rates;
        g.ensure(refused, format!("{rate}: setting tax type 12 was accepted"))?;
        g.ensure(before == after, format!("{rate}: rates changed {before:?} -> {after:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The total tax income and the sum of the twelve per-type incomes differ only by truncation.
    /// Why: the original's GetTaxIncome() returns the ComputeTax result, which sums the unrounded
    /// taxes of all lots and truncates once, while GetTaxIncome(type) truncates each type alone.
    fn tax_income_is_the_sum_of_its_types(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "the total truncates once over all lots; each type truncates alone");
        g.basic_city()?;
        mid_month(g, 1)?;
        let total = g.city().tax_income()?;
        let mut sum = 0i64;
        for t in 0..i32::try_from(TAX_TYPES).unwrap_or(12) {
            sum += g.city().tax_income_type(t)?;
        }
        g.note(format!("tax income {total}, sum of types {sum}"));
        // Each of the 12 types can lose less than 1 to its own truncation; one unit the other way
        // allows for the two sums being computed separately.
        g.ensure(sum <= total + 1 && total - sum <= 12, format!("{inc}: tax income {total} is too far from the sum of the types {sum}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// With every tax rate at 0% no tax is collected. Why: the monthly tax of a type is its taxable
    /// value times its rate.
    fn zero_tax_rates_collect_no_tax(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "the tax income of a type is the taxable value times the type's rate");
        g.basic_city()?;
        for group in [TaxGroup::Residential, TaxGroup::Commercial, TaxGroup::Industrial] {
            g.setup().tax_rate(group, 0.0)?;
        }
        mid_month(g, 2)?;
        let total = g.city().tax_income()?;
        g.ensure(total == 0, format!("{inc}: {total} tax collected with all rates at 0%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Zeroing only the industrial rate leaves the industrial types with no income while the other
    /// groups keep their rates. Why: income per type follows that type's own rate.
    fn zero_industrial_rate_collects_no_industrial_tax(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "the tax income of a type is the taxable value times that type's rate");
        g.basic_city()?;
        let before = g.city().budget()?.tax_rates;
        g.setup().tax_rate(TaxGroup::Industrial, 0.0)?;
        mid_month(g, 2)?;
        for &t in tax_types_of(TaxGroup::Industrial) {
            let v = g.city().tax_income_type(t)?;
            g.ensure(v == 0, format!("{inc}: industrial type {t} collected {v} at 0%"))?;
        }
        let after = g.city().budget()?.tax_rates;
        for &t in tax_types_of(TaxGroup::Residential) {
            let i = usize::try_from(t).unwrap_or(0);
            g.ensure((before[i] - after[i]).abs() < 1e-3, format!("{inc}: residential rate {t} moved {} -> {}", before[i], after[i]))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The monthly income is at least the twelve per-type tax incomes plus the ordinance income.
    /// Why: the original sums GetTaxIncome(type) for the twelve types, each truncated alone (so
    /// their sum can be below the total tax income), the ordinance simulator's income, the
    /// neighbour deals and the other lines, none of which is negative.
    fn monthly_income_contains_tax_and_ordinance_income(g) {
        let inc = original!("cSC4BudgetSimulator::GetTotalMonthlyIncome", "tax income of the 12 types + ordinance income + neighbour deals + income lines");
        g.basic_city()?;
        mid_month(g, 1)?;
        let total = g.city().monthly_income()?;
        let mut tax = 0i64;
        for t in 0..i32::try_from(TAX_TYPES).unwrap_or(12) {
            tax += g.city().tax_income_type(t)?;
        }
        let ord = g.city().ordinance_monthly_income()?;
        g.ensure(total >= tax + ord, format!("{inc}: monthly income {total} is below the types' tax {tax} + ordinance income {ord}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A department's funding set to 50% reads back as 50%. Why: the setter stores the fraction
    /// (clamped to the department's maximum) and the getter returns it.
    fn department_funding_reads_back(g) {
        let f = original!("cSC4DepartmentBudget::SetFundingPercentage", "stores the funding fraction, clamped to the department's maximum allowed funding");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let d = g.city().department(DEPT_POLICE)?;
        g.ensure(d.max_funding >= 0.5, format!("{f}: the police maximum funding is {}", d.max_funding))?;
        g.setup().department_funding(DEPT_POLICE, 0.5)?;
        let now = g.city().department(DEPT_POLICE)?.funding;
        g.ensure((now - 0.5).abs() < 1e-3, format!("{f}: funding reads {now} after setting 0.5"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Funding above the department's maximum is clamped to it. Why: the original limits the
    /// funding percentage to GetMaxAllowedFundingPercentage.
    fn department_funding_is_clamped_to_the_maximum(g) {
        let f = original!("cSC4DepartmentBudget::SetFundingPercentage", "clamps the requested percentage to the maximum allowed funding");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().department_funding(DEPT_POLICE, 7.0)?;
        let d = g.city().department(DEPT_POLICE)?;
        g.ensure(d.funding <= d.max_funding + 1e-3, format!("{f}: funding {} exceeds the maximum {}", d.funding, d.max_funding))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A department with fixed funding ignores a funding change. Why: the original lets only
    /// departments without the fixed flag take a new percentage.
    fn fixed_funding_department_ignores_a_change(g) {
        let f = original!("cSC4DepartmentBudget::SetFundingPercentage", "a department whose funding is fixed keeps its percentage");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let fixed: Vec<_> = g.city().departments()?.into_iter().filter(|(_, d)| d.fixed_funding).collect();
        g.note(format!("{} fixed-funding departments", fixed.len()));
        for (id, d) in fixed {
            let id = u32::try_from(id).map_err(|e| e.to_string())?;
            g.setup().department_funding(id, 0.0)?;
            let now = g.city().department(id)?.funding;
            g.ensure((now - d.funding).abs() < 1e-3, format!("{f}: {} changed {} -> {now}", d.name, d.funding))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The police department's ideal monthly funding does not depend on its funding level. Why: the
    /// original sums each line item's full expense, which is what the department would cost at 100%.
    fn ideal_funding_ignores_the_funding_level(g) {
        let ideal = original!("cSC4DepartmentBudget::GetIdealMonthlyFunding", "sums the full (100%) expense of every line item");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        plop_kiosk(g)?;
        g.setup().department_funding(DEPT_POLICE, 1.0)?;
        mid_month(g, 1)?;
        let full = g.city().department(DEPT_POLICE)?.ideal_monthly_funding;
        g.setup().department_funding(DEPT_POLICE, 0.2)?;
        mid_month(g, 1)?;
        let low = g.city().department(DEPT_POLICE)?.ideal_monthly_funding;
        g.ensure(full > 0, format!("{ideal}: the kiosk adds no ideal funding ({full})"))?;
        g.ensure(full == low, format!("{ideal}: ideal funding {full} at 100% but {low} at 20%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A department's expenses rise with its funding and never exceed its ideal monthly funding. Why:
    /// each line item's current expense is its full expense scaled by the funding fraction.
    fn department_expenses_follow_funding(g) {
        let exp = original!("cSC4DepartmentBudget::GetTotalExpenses", "sums the line items' current expenses, scaled by the funding percentage");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        plop_kiosk(g)?;
        let zero = expenses_at(g, 0.0)?;
        let half = expenses_at(g, 0.5)?;
        let full = expenses_at(g, 1.0)?;
        let ideal = g.city().department(DEPT_POLICE)?.ideal_monthly_funding;
        g.note(format!("expenses at 0/50/100%: {zero}/{half}/{full}, ideal {ideal}"));
        g.ensure(zero <= half && half <= full, format!("{exp}: expenses not monotone: {zero}, {half}, {full}"))?;
        g.ensure(zero < full, format!("{exp}: expenses at 0% ({zero}) are not below those at 100% ({full})"))?;
        g.ensure(full <= ideal, format!("{exp}: expenses {full} at 100% exceed the ideal {ideal}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Cutting the police funding to 0% lowers the monthly expense of the whole budget. Why: the
    /// total monthly expense is the sum of the groups' (departments') expenses plus loans and deals.
    fn funding_cut_lowers_the_monthly_expense(g) {
        let tot = original!("cSC4BudgetSimulator::GetTotalMonthlyExpense", "adds the expense of every budget group, the ordinance expense and the loan payments");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        plop_kiosk(g)?;
        expenses_at(g, 1.0)?;
        let full = g.city().monthly_expense()?;
        expenses_at(g, 0.0)?;
        let none = g.city().monthly_expense()?;
        g.note(format!("monthly expense at 100%: {full}, at 0%: {none}"));
        g.ensure(none < full, format!("{tot}: monthly expense {none} at 0% police funding is not below {full} at 100%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The monthly expense covers the police department's expense. Why: the budget total includes
    /// the totals of every group, and a department's expense is part of its group's.
    fn monthly_expense_covers_a_department(g) {
        let tot = original!("cSC4BudgetSimulator::GetTotalMonthlyExpense", "adds the expense of every budget group, so it is at least one department's expense");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        plop_kiosk(g)?;
        let police = expenses_at(g, 1.0)?;
        let total = g.city().monthly_expense()?;
        g.ensure(total >= police, format!("{tot}: monthly expense {total} is below the police expense {police}"))?;
        g.check_invariants()
    }
);
