//! Bug hunt: municipal finance pushed to its edges on a built city. Bonds issued one increment at a time until the simulator refuses one and then paid down by the months; every department's funding at 0%, then 120% (over the cap), then 100%; the R/C/I taxes at 0%, 20% and back to 9%; every ordinance turned on and off; funds at zero and below. Months run between the steps.
//! The budget sheet itself is opened and closed with clicks around the changes (its non-modal part, as tests/player_full_session.rs). The loans, taxes, ordinances and expense pages are modal loops the harness cannot click into yet (tests/areas_budget.rs), so the values go through `g.setup()`, which calls the same bond, tax, ordinance and funding setters that their accept buttons call. TODO(e2e-ui): drive those pages once Script can click inside a modal by id.
//! What must hold: no panic, no dialog left open, the date only moves forward, the funds and every budget figure stay finite (no underflow wrapping into huge numbers), and each value set reads back as stored (funding clamped to the department's maximum).
//! Each test boots its own game in a child process and skips without game data.

use av_e2e::state::TaxGroup;
use av_e2e::state::budget::BudgetState;
use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::{Game, e2e_test, ids, original};

/// Anything above this is an underflow or overflow, not money (`Game::check_state` uses 1e12).
const MONEY_CAP: i64 = 1_000_000_000_000;

/// The small and the expanded budget sheet; showing the window displays one of them.
const SMALL_SHEET: &str = "0xaa3ac000";
const FULL_SHEET: &str = "0xaa3ac001";

/// The date and the money after a step: the date never goes back and no budget figure is out of
/// range.
fn check_money(g: &Game, step: &str, last_day: &mut i64) -> Result<BudgetState, String> {
    let d = g.date()?;
    g.ensure(
        d.day_number >= *last_day,
        format!("{step}: the date went back: day {} -> {} ({d:?})", *last_day, d.day_number),
    )?;
    *last_day = d.day_number;
    let b = g.city().budget()?;
    let figures = [
        ("funds", b.funds),
        ("tax income", b.tax_income),
        ("monthly income", b.monthly_income),
        ("monthly expense", b.monthly_expense),
        ("ytd income", b.ytd_income),
        ("ytd expenses", b.ytd_expenses),
        ("est income", b.est_income),
        ("est expenses", b.est_expenses),
        ("total borrowed", b.total_borrowed),
        ("monthly bond payments", b.monthly_bond_payments),
        ("bond limit", b.bond_limit),
    ];
    for (name, v) in figures {
        g.ensure(v.abs() < MONEY_CAP, format!("{step}: {name} out of range: {v}"))?;
    }
    for (id, dep) in &b.departments {
        g.ensure(
            dep.total_expenses.abs() < MONEY_CAP && dep.ideal_monthly_funding.abs() < MONEY_CAP,
            format!("{step}: department {id:#x} ({}) figures out of range: {dep:?}", dep.name),
        )?;
        g.ensure(
            dep.funding.is_finite() && dep.funding >= 0.0,
            format!("{step}: department {} funding {}", dep.name, dep.funding),
        )?;
    }
    for (i, r) in b.tax_rates.iter().enumerate() {
        g.ensure(r.is_finite() && *r >= 0.0, format!("{step}: tax rate {i} is {r}"))?;
    }
    g.check_state()?;
    Ok(b)
}

/// Shows a Mayor-panel target: the Mayor tab toggles its panel, so it is clicked only when the
/// target is hidden, and once more when the first click hid it.
fn show_mayor_target(g: &Game, target: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(target) {
            return Ok(());
        }
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(3);
    }
    g.ensure(g.visible(target), format!("{target} is not on screen after the Mayor tab"))
}

/// The budget sheet opened with clicks (the info panel's button, then the expanded sheet), drawn
/// for a few frames with the values of the moment, then closed.
fn glance_at_budget(g: &Game) -> Result<(), String> {
    show_mayor_target(g, ids::budget::BUTTON)?;
    g.tap_path(ids::budget::BUTTON)?;
    g.frames(2);
    // The sheet comes back on the page it was left on (ShowWindow picks the small or the expanded
    // sheet from the balance-sheet page), so the expand click is only needed from the small one.
    if !g.visible(FULL_SHEET) {
        g.ensure(g.visible(ids::budget::EXPAND), "the budget button showed neither budget sheet")?;
        g.tap_path(ids::budget::EXPAND)?;
    }
    g.frames(5);
    g.ensure(g.visible(FULL_SHEET), "the expanded budget sheet is not on screen")?;
    // Neither sheet has a close button on screen: the corner buttons only fold it away and unfold it again, and the budget button only shows it. Showing a Mayor sub-panel displays the panel asked for and hides the others; it never toggles. The Mayor tab closes its panel with the sheet in it; a sheet left open would make the next glance's budget-button click find no small sheet.
    g.tap_path(ids::tab::MAYOR)?;
    g.frames(3);
    g.ensure(
        !g.visible(SMALL_SHEET) && !g.visible(FULL_SHEET),
        "the budget sheet is still open after the Mayor tab closed its panel",
    )?;
    Ok(())
}

e2e_test!(
    /// Bonds of one increment each until IssueBond refuses one (or a generous cap): each accepted
    /// bond adds exactly its amount to the total borrowed and one loan; the monthly payments are
    /// the sum of the loans'; then the months pay them down (a loan's time left shrinks) while the
    /// funds are first at zero and then below it.
    fn bonds_up_to_the_cap_then_paid_down_with_empty_coffers(g) {
        let issue = original!("cSC4BudgetSimulator::IssueBond", "a bond adds its amount to the funds and the loans; over the current bond limit it is refused");
        let pay = original!("cSC4BudgetSimulator::GetTotalMonthlyBondPayments", "the monthly bond payments are the sum of the loans' payments");
        let monthly = original!("cSC4BudgetSimulator::DoMonthlySimulation", "each month pays every loan once, so its time left shrinks");
        g.basic_city()?;
        let mut last = g.date()?.day_number;
        let b0 = check_money(g, "start", &mut last)?;
        let incr = b0.bond_increment;
        g.ensure(incr > 0 && incr < i64::from(u32::MAX), format!("{issue}: the bond increment is {incr}"))?;
        // Room for every bond the limit allows, plus two to see the refusal.
        let cap = (b0.bond_limit / incr).clamp(0, 60) + 2;
        let mut accepted = 0;
        let mut refused = false;
        for i in 0..cap {
            let before = g.city().budget()?;
            match g.setup().issue_bond(incr as u32) {
                Ok(()) => {
                    g.frames(2);
                    let after = check_money(g, &format!("bond {i}"), &mut last)?;
                    accepted += 1;
                    g.ensure(after.total_borrowed == before.total_borrowed + incr, format!("{issue}: bond {i}: total borrowed {} -> {} for a bond of {incr}", before.total_borrowed, after.total_borrowed))?;
                    g.ensure(after.loans.len() == before.loans.len() + 1, format!("{issue}: bond {i}: loans {} -> {}", before.loans.len(), after.loans.len()))?;
                    let sum: i64 = after.loans.iter().map(|l| l.monthly_payment).sum();
                    g.ensure(after.monthly_bond_payments == sum, format!("{pay}: bond {i}: monthly payments {} != the loans' sum {sum}", after.monthly_bond_payments))?;
                }
                Err(e) => {
                    g.note(format!("{issue}: bond {i} refused ({e}); borrowed {}, limit {}", before.total_borrowed, before.bond_limit));
                    let after = g.city().budget()?;
                    g.ensure(after.total_borrowed == before.total_borrowed && after.funds == before.funds, format!("{issue}: a refused bond changed the books: {} -> {} borrowed, {} -> {} funds", before.total_borrowed, after.total_borrowed, before.funds, after.funds))?;
                    refused = true;
                    break;
                }
            }
        }
        g.note(format!("{accepted} bonds accepted, refused: {refused}"));
        g.ensure(accepted > 0, format!("{issue}: no bond was accepted (limit {}, increment {incr})", b0.bond_limit))?;
        glance_at_budget(g)?;

        // Empty coffers: the bond payments still come due.
        let time_left = |b: &BudgetState| -> Vec<i32> { b.loans.iter().map(|l| l.years_left * 12 + l.months_left).collect() };
        let t0 = time_left(&g.city().budget()?);
        g.setup().funds(0)?;
        g.run_months(1)?;
        g.run_days(2)?;
        check_money(g, "a month at zero funds", &mut last)?;
        // In debt but above the floor: at a month's end, funds at or below the minimum allowable funds (`min_allowable_funds`) post a funds-below-minimum event, which sends the player back to the region; a quarter of the floor leaves two months of bond payments room.
        let floor = g.city().budget()?.min_allowable_funds;
        let debt = if floor < 0 { floor / 4 } else { -1_000 };
        g.note(format!("debt {debt} (minimum allowable funds {floor})"));
        g.setup().funds(debt)?;
        g.run_months(2)?;
        g.run_days(2)?;
        let b = check_money(g, "two months in debt", &mut last)?;
        let t1 = time_left(&b);
        g.note(format!("loan time left {t0:?} -> {t1:?}"));
        g.ensure(t1.len() <= t0.len(), format!("{monthly}: loans grew from {} to {} without a bond", t0.len(), t1.len()))?;
        g.ensure(t1.iter().zip(&t0).any(|(a, b)| a < b) || t1.len() < t0.len(), format!("{monthly}: no loan was paid down in three months: {t0:?} -> {t1:?}"))?;
        glance_at_budget(g)?;
        g.setup().funds(1_000_000)?;
        g.run_months(1)?;
        check_money(g, "funds restored", &mut last)?;
        g.check_second_save_identical()?;
        g.finish()
    }
);

e2e_test!(
    /// Every department that is not fixed-funded: 0%, a month, 120% (above the 100% most allow), a
    /// month, 100%, a month. Each value reads back as set, clamped to the department's maximum;
    /// fixed-funded departments keep their funding.
    fn every_department_at_zero_then_over_the_cap_then_full(g) {
        let set = original!("cSC4DepartmentBudget::SetFundingPercentage", "the funding is the fraction set, clamped to GetMaxAllowedFundingPercentage; fixed funding ignores it");
        g.basic_city()?;
        g.setup().funds(10_000_000)?;
        let mut last = g.date()?.day_number;
        let b0 = check_money(g, "start", &mut last)?;
        g.ensure(!b0.departments.is_empty(), "the budget simulator lists no department")?;
        g.note(format!("departments: {:?}", b0.departments.iter().map(|(id, d)| (format!("{id:#x}"), d.name.clone(), d.funding, d.max_funding, d.fixed_funding)).collect::<Vec<_>>()));
        for level in [0.0f32, 1.2, 1.0] {
            for (&id, d0) in &b0.departments {
                g.setup().department_funding(id as u32, level)?;
                let d = g.city().department(id as u32)?;
                let want = if d0.fixed_funding { d0.funding } else { level.min(d.max_funding) };
                g.ensure((d.funding - want).abs() < 0.005, format!("{set}: department {:#x} ({}) funding {} after setting {level} (max {}, fixed {}), want {want}", id, d.name, d.funding, d.max_funding, d0.fixed_funding))?;
            }
            g.frames(3);
            glance_at_budget(g)?;
            g.run_months(1)?;
            g.run_days(2)?;
            check_money(g, &format!("a month with every department at {level}"), &mut last)?;
        }
        g.check_second_save_identical()?;
        g.finish()
    }
);

e2e_test!(
    /// The R, C and I taxes at 0%, then 20%, then back to 9%, a month at each, read back after
    /// each set; then every ordinance of the simulator made available and turned on, a month, all
    /// turned off, a month. Nothing must go out of range, and an ordinance turned off stays off.
    fn taxes_at_the_extremes_and_every_ordinance_toggled(g) {
        let rate = original!("cSC4BudgetSimulator::SetTaxRate", "the rate of a tax type is stored as given; GetTaxRate answers it");
        let on = original!("cSC4OrdinanceSimulator::SetOrdinanceOn", "the ordinances page's accept button turns an available ordinance on or off");
        g.basic_city()?;
        g.setup().funds(10_000_000)?;
        let mut last = g.date()?.day_number;
        check_money(g, "start", &mut last)?;
        let groups = [TaxGroup::Residential, TaxGroup::Commercial, TaxGroup::Industrial];
        for pct in [0.0f32, 20.0, 9.0] {
            for grp in groups {
                g.setup().tax_rate(grp, pct)?;
                for &t in av_e2e::state::budget::tax_types_of(grp) {
                    let got = g.city().tax_rate_type(t)?;
                    g.ensure((got - pct).abs() < 0.01, format!("{rate}: {grp:?} tax type {t} reads {got} after setting {pct}"))?;
                }
            }
            glance_at_budget(g)?;
            g.run_months(1)?;
            g.run_days(2)?;
            let b = check_money(g, &format!("a month at {pct}% taxes"), &mut last)?;
            g.note(format!("taxes {pct}%: tax income {}, funds {}", b.tax_income, b.funds));
        }

        let all: Vec<OrdinanceId> = g.city().ordinance_ids()?;
        g.ensure(!all.is_empty(), "the ordinance simulator lists no ordinance")?;
        let mut turned_on = Vec::new();
        for &id in &all {
            if !g.city().ordinance_is_available(id)?
                && let Err(e) = g.setup().ordinance_available(id, true)
            {
                g.note(format!("ordinance {:#x}: not made available ({e})", id.0));
                continue;
            }
            match g.setup().ordinance_on(id, true) {
                Ok(()) => {
                    g.ensure(g.city().ordinance_is_on(id)?, format!("{on}: ordinance {:#x} is not on after SetOrdinanceOn(true) succeeded", id.0))?;
                    turned_on.push(id);
                }
                Err(e) => g.note(format!("ordinance {:#x}: not turned on ({e})", id.0)),
            }
        }
        g.note(format!("{} of {} ordinances on", turned_on.len(), all.len()));
        g.ensure(!turned_on.is_empty(), format!("{on}: no ordinance could be turned on"))?;
        glance_at_budget(g)?;
        g.run_months(1)?;
        g.run_days(2)?;
        let s = g.city().ordinances()?;
        g.note(format!("ordinances month: expense {}, income {}", s.monthly_expense, s.monthly_income));
        g.ensure(s.monthly_expense.abs() < MONEY_CAP && s.monthly_income.abs() < MONEY_CAP, format!("ordinance totals out of range: {} / {}", s.monthly_expense, s.monthly_income))?;
        check_money(g, "a month with every ordinance on", &mut last)?;
        for &id in &turned_on {
            g.setup().ordinance_on(id, false)?;
        }
        // Off then on then off again in one frame, as a player who keeps clicking a check box.
        if let Some(&id) = turned_on.first() {
            g.setup().ordinance_on(id, true)?;
            g.setup().ordinance_on(id, false)?;
        }
        g.run_months(1)?;
        g.run_days(2)?;
        for &id in &turned_on {
            g.ensure(!g.city().ordinance_is_on(id)?, format!("{on}: ordinance {:#x} is on a month after it was turned off", id.0))?;
        }
        check_money(g, "a month with every ordinance off", &mut last)?;
        g.check_second_save_identical()?;
        g.finish()
    }
);
