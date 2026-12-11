//! A bond of the bond increment: the loan's payment and full cost agree with each other and the
//! monthly simulation charges the payment. The bond itself is issued with `g.setup()`: the loans
//! page of the budget window is a modal loop (see tests/areas_budget.rs).

use av_e2e::{Template, e2e_test, original};

e2e_test!(
    /// A bond of one bond increment has payment == GetMonthlyPaymentForLoan, full cost == payment x
    /// loan months, and a month later the funds fell by at least the bond payment.
    fn bond_payment_full_cost_and_monthly_charge_agree(g) {
        let incr = original!("cISC4BudgetSimulator::GetBondIncrement", "the size of one bond; the loans page issues bonds in multiples of it");
        let pay = original!("cSC4BudgetSimulator::GetMonthlyPaymentForLoan", "the monthly payment of a loan amount; the total monthly bond payments are the sum of these");
        let cost = original!("cSC4BudgetSimulator::GetFullCostOfLoan", "full cost = GetMonthlyPaymentForLoan(amount) x loanTimeInMonths (decompile SC4BudgetSimulator.cpp:2327)");
        let months = original!("cSC4BudgetSimulator::GetLoanTimeInMonths", "the number of monthly payments a loan runs for");
        let monthly = original!("cSC4BudgetSimulator::DoMonthlySimulation", "the monthly step pays the bond payments out of the funds");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let amount = g.city().budget()?.bond_increment;
        g.ensure(amount > 0, format!("{incr}: the bond increment is {amount}"))?;
        g.ensure(g.city().bond_limit()? >= amount, format!("{incr}: the bond limit {} is below one increment {amount}", g.city().bond_limit()?))?;
        // TODO(e2e-ui): the loans page is modal; the accept button's effect is IssueBond.
        g.setup().issue_bond(amount as u32)?;
        g.frames(3);
        let payment = g.city().monthly_payment_for_loan(amount)?;
        g.ensure(payment > 0, format!("{pay}: the payment for {amount} is {payment}"))?;
        let total = g.city().monthly_bond_payments()?;
        g.ensure(total == payment, format!("{pay}: total monthly bond payments {total} != payment {payment} for the only loan"))?;
        let n = g.city().loan_time_in_months()? as i64;
        g.ensure(n > 0, format!("{months}: the loan time is {n} months"))?;
        let full = g.city().full_cost_of_loan(amount)?;
        g.ensure(full == payment * n, format!("{cost}: full cost {full} != payment {payment} x {n} months"))?;
        g.ensure(full >= amount, format!("{cost}: full cost {full} is below the principal {amount}"))?;
        let f0 = g.funds()?;
        g.run_months(1)?;
        // The month changes during the date tick, but the budget agent is delivered a tick later, so it can run after the date has already moved on.
        // Two more days get past the monthly step, which fires once, so the payment is charged exactly once.
        g.run_days(2)?;
        let f1 = g.funds()?;
        g.note(format!("funds {f0} -> {f1}, bond payment {payment}"));
        g.ensure(f1 <= f0 - payment, format!("{monthly}: funds {f0} -> {f1} after a month, fell by less than the bond payment {payment}"))?;
        g.check_invariants()
    }
);
