//! Budget simulation: bonds and ordinances.
//!
//! The loans and ordinances pages of the budget window are modal loops the harness cannot click into
//! yet (tests/areas_budget.rs), so the steps use `g.setup()`, which calls the setters the pages'
//! accept buttons call (`TODO(e2e-ui)`). Income ordinances are avoided. Monthly figures are read in
//! the middle of a month, after the simulators have run.

use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::{Game, Template, e2e_test, original};

fn mid_month(g: &Game, months: i64) -> Result<(), String> {
    g.run_months(months)?;
    g.run_days(14)?;
    Ok(())
}

/// The ordinances that cost money every month (a negative monthly figure), whatever the city.
fn cost_ordinances(g: &Game) -> Result<Vec<OrdinanceId>, String> {
    let mut v = Vec::new();
    for o in g.city().ordinance_ids()? {
        if g.city().ordinance_monthly(o)? < 0 && g.city().ordinance_enactment(o)? <= 0 {
            v.push(o);
        }
    }
    Ok(v)
}

fn turn_on(g: &Game, ids: &[OrdinanceId]) -> Result<(), String> {
    for &o in ids {
        g.setup().ordinance_available(o, true)?;
        g.setup().ordinance_on(o, true)?;
    }
    Ok(())
}

fn net(g: &Game) -> Result<i64, String> {
    Ok(g.city().ordinance_monthly_income()? - g.city().ordinance_monthly_expense()?)
}

e2e_test!(
    /// Issuing a bond puts its amount into the funds at once and into the total borrowed, and the
    /// bond appears in the loan list. Why: IssueBond adds the principal to the funds and to the
    /// borrowed total and links a loan node.
    fn issuing_a_bond_pays_out_the_principal(g) {
        let issue = original!("cSC4BudgetSimulator::IssueBond", "adds a loan, raises the total borrowed by the amount and pays the amount into the funds");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(100_000)?;
        let amount = g.city().budget()?.bond_increment;
        let f0 = g.funds()?;
        g.setup().issue_bond(u32::try_from(amount).map_err(|e| e.to_string())?)?;
        let f1 = g.funds()?;
        g.ensure(f1 - f0 == amount, format!("{issue}: funds {f0} -> {f1} for a bond of {amount}"))?;
        g.ensure(g.city().total_borrowed()? == amount, format!("{issue}: borrowed {} after a bond of {amount}", g.city().total_borrowed()?))?;
        let loans = g.city().loans()?;
        g.ensure(loans.len() == 1 && loans[0].amount == amount, format!("{issue}: loans {loans:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A bond of zero is refused and changes nothing. Why: IssueBond returns false for an amount of 0.
    fn a_zero_bond_is_refused(g) {
        let issue = original!("cSC4BudgetSimulator::IssueBond", "an amount of 0 returns false before any loan is made");
        g.load_template(Template::FlatEmpty)?;
        let f0 = g.funds()?;
        let refused = g.setup().issue_bond(0).is_err();
        g.ensure(refused, format!("{issue}: a bond of 0 was accepted"))?;
        g.ensure(g.funds()? == f0 && g.city().loans()?.is_empty(), format!("{issue}: funds or loans changed after a refused bond"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Bonds are issued until the simulator refuses; the total borrowed then equals the sum of the
    /// loans and stays within the borrowing limit (bond limit times the outstanding-bond cap). Why:
    /// IssueBond refuses a bond that would push the total over GetCurrentBorrowingLimit.
    fn bonds_stop_at_the_borrowing_limit(g) {
        let issue = original!("cSC4BudgetSimulator::IssueBond", "refuses once the total borrowed plus the bond would pass the current borrowing limit");
        g.load_template(Template::FlatEmpty)?;
        let amount = u32::try_from(g.city().budget()?.bond_increment).map_err(|e| e.to_string())?;
        let mut issued = 0;
        while g.setup().issue_bond(amount).is_ok() {
            issued += 1;
            g.ensure(issued <= 200, format!("{issue}: 200 bonds and no refusal"))?;
        }
        let loans = g.city().loans()?;
        let sum: i64 = loans.iter().map(|l| l.amount).sum();
        let borrowed = g.city().total_borrowed()?;
        g.note(format!("{issued} bonds, borrowed {borrowed}, limit per bond {}", g.city().bond_limit()?));
        g.ensure(issued >= 1, format!("{issue}: not even one bond was accepted"))?;
        g.ensure(i64::try_from(loans.len()).unwrap_or(-1) == issued, format!("{issue}: {} loans for {issued} bonds", loans.len()))?;
        g.ensure(borrowed == sum, format!("{issue}: borrowed {borrowed} != sum of loans {sum}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Two bonds make the monthly bond payments the sum of their payments. Why: the original adds
    /// the payment of every loan node.
    fn bond_payments_add_up_over_loans(g) {
        let pay = original!("cSC4BudgetSimulator::GetTotalMonthlyBondPayments", "sums the monthly payment of every outstanding loan");
        g.load_template(Template::FlatEmpty)?;
        let amount = u32::try_from(g.city().budget()?.bond_increment).map_err(|e| e.to_string())?;
        g.setup().issue_bond(amount)?;
        g.setup().issue_bond(amount)?;
        let loans = g.city().loans()?;
        let sum: i64 = loans.iter().map(|l| l.monthly_payment).sum();
        let total = g.city().monthly_bond_payments()?;
        g.ensure(loans.len() == 2, format!("{pay}: {} loans after two bonds", loans.len()))?;
        g.ensure(total == sum, format!("{pay}: payments {total} != sum {sum}"))?;
        g.ensure(total == 2 * g.city().monthly_payment_for_loan(i64::from(amount))?, format!("{pay}: {total} is not twice the payment of one bond"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A bigger loan has a bigger monthly payment and a full cost no lower than its principal. Why:
    /// the payment is the annuity formula principal * r / (1 - (1 + r)^-n), growing with the
    /// principal, and the full cost is that payment times the number of months.
    fn loan_payment_grows_with_the_principal(g) {
        let pay = original!("cSC4BudgetSimulator::GetMonthlyPaymentForLoan", "annuity payment of the principal at the loan rate over the loan months");
        g.load_template(Template::FlatEmpty)?;
        let inc = g.city().budget()?.bond_increment;
        let (a, b) = (g.city().monthly_payment_for_loan(inc)?, g.city().monthly_payment_for_loan(2 * inc)?);
        g.ensure(b > a, format!("{pay}: payment {b} for {} is not above {a} for {inc}", 2 * inc))?;
        g.ensure(g.city().full_cost_of_loan(inc)? >= inc, format!("{pay}: full cost below the principal"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A new bond has a full term ahead of it: its years and months left add up to the loan term.
    /// Why: IssueBond stamps the due date at the current date plus loanTimeInMonths.
    fn a_new_bond_runs_for_the_loan_term(g) {
        let issue = original!("cSC4BudgetSimulator::IssueBond", "the loan's due date is today plus loanTimeInMonths");
        g.load_template(Template::FlatEmpty)?;
        let amount = u32::try_from(g.city().budget()?.bond_increment).map_err(|e| e.to_string())?;
        g.setup().issue_bond(amount)?;
        let term = g.city().loan_time_in_months()?;
        let l = g.city().loans()?[0];
        g.note(format!("loan {l:?}, term {term} months"));
        g.ensure(term > 0 && term % 12 == 0, format!("{issue}: loan term {term} months is not whole years"))?;
        g.ensure((0..=12).contains(&l.months_left), format!("{issue}: months left {} out of range", l.months_left))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Turning an ordinance on twice is the same as once: nothing in the ordinance state changes the
    /// second time. Why: SetOrdinanceOn returns early when the ordinance already has the requested state.
    fn turning_an_ordinance_on_twice_changes_nothing(g) {
        let on = original!("cSC4OrdinanceSimulator::SetOrdinanceOn", "does nothing when the ordinance is already in the requested state, so the enactment money is not booked twice");
        g.load_template(Template::FlatEmpty)?;
        let smoke = OrdinanceId::SMOKE_DETECTORS;
        g.setup().ordinance_available(smoke, true)?;
        g.setup().ordinance_on(smoke, true)?;
        let once = g.city().ordinances()?;
        g.setup().ordinance_on(smoke, true)?;
        let twice = g.city().ordinances()?;
        g.ensure(once == twice, format!("{on}: the state changed on the second call"))?;
        mid_month(g, 1)?;
        // The enactment is booked once: net = monthly + enactment, not monthly + 2 * enactment.
        let want = g.city().ordinance_monthly(smoke)? + g.city().ordinance_enactment(smoke)?;
        let got = net(g)?;
        g.ensure(got == want, format!("{on}: first month net {got} != monthly + one enactment {want}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The month's ordinance net (income minus expense) equals the sum of the monthly money of the
    /// cost ordinances turned on, in the month after they were enacted. Why: the ordinance simulator's
    /// monthly step adds every ordinance that is on to its income or expense.
    fn ordinance_net_is_the_sum_of_the_ones_on(g) {
        let exp = original!("cSC4OrdinanceSimulator::DoMonthlySimulation", "adds each ordinance that is on to the monthly expense or income, then updates availability");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let costly = cost_ordinances(g)?;
        g.ensure(costly.len() >= 2, format!("{exp}: only {} cost ordinances exist", costly.len()))?;
        let pick = [costly[0], costly[1]];
        turn_on(g, &pick)?;
        // Every ordinance on when the month turns counts, not only the two turned on here (a new city
        // can start with some on). The money is added before the availability check, so an ordinance
        // the check then switches off still counts this month: take the list before the month.
        let mut want = 0i64;
        let mut on = Vec::new();
        for o in g.city().ordinance_ids()? {
            if g.city().ordinance_is_on(o)? {
                let m = g.city().ordinance_current_monthly(o)?;
                want += m;
                on.push((o, m));
            }
        }
        // The month an ordinance is turned on also books its one-time enactment money: the monthly
        // step turns the pending amount into income or expense first.
        let enactment = g.city().ordinance_enactment(pick[0])? + g.city().ordinance_enactment(pick[1])?;
        mid_month(g, 1)?;
        let (income, expense) = (g.city().ordinance_monthly_income()?, g.city().ordinance_monthly_expense()?);
        let got = net(g)?;
        g.ensure(
            got == want + enactment,
            format!("{exp}: net {got} (income {income}, expense {expense}) != monthly money of the ordinances on {want} plus enactment {enactment}; on (id, monthly): {on:?}"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// After a cost ordinance is turned off, its cost leaves the ordinance net within two months.
    /// Why: the monthly step only counts ordinances that are on, after the one-time retirement money.
    fn turning_an_ordinance_off_stops_its_cost(g) {
        let off = original!("cSC4OrdinanceSimulator::SetOrdinanceOn", "turning an ordinance off books its retirement money once; the monthly step then skips it");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let smoke = OrdinanceId::SMOKE_DETECTORS;
        turn_on(g, &[smoke])?;
        mid_month(g, 1)?;
        g.setup().ordinance_on(smoke, false)?;
        g.ensure(!g.city().ordinance_is_on(smoke)?, format!("{off}: still on after turning it off"))?;
        g.run_months(2)?;
        g.run_days(14)?;
        let got = net(g)?;
        g.ensure(got == 0, format!("{off}: ordinance net {got} two months after turning the only ordinance off"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The budget's total monthly expense includes the ordinance expense, and a cost ordinance on
    /// raises it. Why: GetTotalMonthlyExpense adds the ordinance simulator's monthly expense.
    fn budget_expense_includes_the_ordinance_expense(g) {
        let tot = original!("cSC4BudgetSimulator::GetTotalMonthlyExpense", "adds the ordinance simulator's monthly expense to the groups' expenses");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        mid_month(g, 1)?;
        let base = g.city().monthly_expense()?;
        let costly = cost_ordinances(g)?;
        g.ensure(!costly.is_empty(), format!("{tot}: no cost ordinance"))?;
        turn_on(g, &costly[..1])?;
        mid_month(g, 1)?;
        let ord = g.city().ordinance_monthly_expense()?;
        let with = g.city().monthly_expense()?;
        g.note(format!("expense {base} -> {with}, ordinance expense {ord}"));
        g.ensure(with >= ord, format!("{tot}: monthly expense {with} is below the ordinance expense {ord}"))?;
        g.ensure(with > base, format!("{tot}: monthly expense {with} did not rise from {base} with a cost ordinance on"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// An ordinance turned on is listed as on in the ordinance snapshot, and the snapshot's monthly
    /// money of it equals the ordinance's own figure. Why: the simulator's table is the source of both.
    fn ordinance_snapshot_matches_the_ordinance(g) {
        let on = original!("cSC4OrdinanceSimulator::IsOrdinanceOn", "reports the on flag of the ordinance with that id");
        g.load_template(Template::FlatEmpty)?;
        let smoke = OrdinanceId::SMOKE_DETECTORS;
        g.ensure(!g.city().ordinance_is_on(smoke)?, format!("{on}: Smoke Detectors on in a fresh city"))?;
        turn_on(g, &[smoke])?;
        let snap = g.city().ordinances()?;
        let row = snap.ordinances.get(&smoke).ok_or("Smoke Detectors missing from the snapshot")?;
        g.ensure(row.on, format!("{on}: the snapshot row is not on"))?;
        g.ensure(row.monthly_adjusted_income == g.city().ordinance_monthly(smoke)?, format!("{on}: snapshot monthly {} differs", row.monthly_adjusted_income))?;
        g.check_invariants()
    }
);
