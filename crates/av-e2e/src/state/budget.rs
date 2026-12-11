//! The city's money: the simulator's funds, taxes, bonds, group and department totals, and the budget of each department. Money is `i64`.
//! Tax rates are in PERCENT (9.0 = 9%): the taxes window turns the spinner's tenths of a percent into the rate with `p2 / 10.0f` before calling `set_tax_rate(i, p2 / 10.0)`, and the simulator's default rates are in percent too. The int index of the tax rate getter and setter is a TAX TYPE 0..=11 (the simulator keeps 12 entries of rate + taxable value, 128 bytes apart; an index above 11 answers 0 and is ignored): the type of a building is given by `av_sim::budget_simulator::TAX_TYPE_BY_PURPOSE_AND_WEALTH`:
//! - 0, 1, 2: residential $, $$, $$$ (purpose row 1, wealth 1..3);
//! - 3, 4, 5: commercial $, $$, $$$ (purpose rows 2 and 4; offices of wealth 2, 3 are 6, 7);
//! - 8..11: agriculture, dirty, manufacturing, high-tech industry (purpose rows 5..8, any wealth).
//!   The taxes window shows nine fields mapped by `sTaxTypeTable` to types `[0,3,9, 1,4,10, 2,5,11]`: columns residential, commercial, industrial; rows $, $$, $$$. (The commit paths pass the field number itself to the setter; that is kept as is.)
//!   [`TaxGroup`] + [`Wealth`] here name the window's cell: residential 0..2, commercial 3..5, industrial 9..11; [`City::tax_rate_type`] reads any raw type.

use std::collections::BTreeMap;

use av_iface::{BudgetSimulator_LoanInfo, BudgetSimulatorInterface, DepartmentBudgetInterface, Percentage};
use std::rc::Rc;

use super::setup::Setup;
use super::{City, R, TaxGroup, Wealth};
use crate::{leaf_diff, snapshot};

/// The number of tax types the simulator keeps (its array uses a 128-byte stride; the tax rate getter answers 0 above 11).
pub const TAX_TYPES: usize = 12;

/// The tax type (index of the tax rate getter/setter) of a cell of the taxes window: the group's column of `sTaxTypeTable` and the wealth's row.
pub fn tax_type(group: TaxGroup, wealth: Wealth) -> i32 {
    let w = wealth.raw() as i32 - 1;
    match group {
        TaxGroup::Residential => w,
        TaxGroup::Commercial => 3 + w,
        TaxGroup::Industrial => 9 + w,
    }
}

/// Every tax type of a group (what [`Setup::tax_rate`] sets): residential 0..=2, commercial
/// 3..=7 (services 3..5, offices 6..7), industrial 8..=11 (agriculture and the three industries).
pub fn tax_types_of(group: TaxGroup) -> &'static [i32] {
    match group {
        TaxGroup::Residential => &[0, 1, 2],
        TaxGroup::Commercial => &[3, 4, 5, 6, 7],
        TaxGroup::Industrial => &[8, 9, 10, 11],
    }
}

/// One bond.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loan {
    /// Months until the due date (0..11).
    pub months_left: i32,
    pub years_left: i32,
    /// Amount borrowed.
    pub amount: i64,
    /// The loan node also holds this amount: issuing a bond stores the amount again.
    pub balance: i64,
    /// Monthly payment of the bond.
    pub monthly_payment: i64,
}

impl From<BudgetSimulator_LoanInfo> for Loan {
    fn from(l: BudgetSimulator_LoanInfo) -> Loan {
        Loan {
            months_left: l.months_left,
            years_left: l.years_left,
            amount: l.amount,
            balance: l.amount_copy,
            monthly_payment: l.monthly_payment,
        }
    }
}

/// A budget group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    /// Sum of the group's departments' GetTotalExpenses.
    pub total_expenses: i64,
    /// Sum of the group's departments' GetTotalIncome.
    pub total_income: i64,
}

/// A department's budget (DepartmentBudgetInterface).
#[derive(Clone, Debug, PartialEq)]
pub struct Department {
    pub name: String,
    pub group: i32,
    pub fixed_funding: bool,
    /// The funding level as a fraction 0.0..=1.0 (the percentage type holds the fraction: `new(v, false)` multiplies by 0.01).
    pub funding: f32,
    /// The maximum allowed funding, as a fraction.
    pub max_funding: f32,
    /// The ideal monthly funding: sum of the line items' full expenses.
    pub ideal_monthly_funding: i64,
    /// The total expenses: sum of the line items' current expenses.
    pub total_expenses: i64,
    /// The total income.
    pub total_income: i64,
}

leaf_diff!(Loan, Group, Department);

snapshot! {
    /// The money of the city (BudgetSimulator).
    pub struct BudgetState {
        /// The total funds.
        pub funds: i64,
        /// The minimum allowable funds.
        pub min_allowable_funds: i64,
        /// The tax rate for each tax type 0..=11, in percent; see the module doc for the type numbering.
        pub tax_rates: Vec<f32>,
        /// The total tax income.
        pub tax_income: i64,
        /// The tax income for each of the 12 tax types.
        pub tax_income_by_type: Vec<i64>,
        /// The year-to-date income.
        pub ytd_income: i64,
        /// The year-to-date expenses.
        pub ytd_expenses: i64,
        /// The estimated income.
        pub est_income: i64,
        /// The estimated expenses.
        pub est_expenses: i64,
        /// The total monthly income.
        pub monthly_income: i64,
        /// The total monthly expense.
        pub monthly_expense: i64,
        /// The total yearly income.
        pub yearly_income: i64,
        /// The total yearly expense.
        pub yearly_expense: i64,
        /// The total borrowed.
        pub total_borrowed: i64,
        /// The total monthly bond payments.
        pub monthly_bond_payments: i64,
        /// The current bond limit.
        pub bond_limit: i64,
        /// The bond increment.
        pub bond_increment: i64,
        /// The loan term in months.
        pub loan_months: i32,
        /// All loans, in the simulator's order.
        pub loans: Vec<Loan>,
        /// All groups, by group id.
        pub groups: BTreeMap<u32, Group>,
        /// The department budgets of every group, by department id.
        pub departments: BTreeMap<i32, Department>,
    }
}

impl City {
    fn budget_sim(&self) -> R<Rc<dyn BudgetSimulatorInterface>> {
        self.get("budget simulator", |c| c.get_budget_simulator())
    }

    /// The total funds.
    pub fn funds(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_total_funds())
    }

    /// The tax rate of a raw tax type 0..=11, in percent.
    pub fn tax_rate_type(&self, tax_type: i32) -> R<f32> {
        if !(0..TAX_TYPES as i32).contains(&tax_type) {
            return Err(format!("tax type {tax_type} is outside 0..{TAX_TYPES}"));
        }
        Ok(self.budget_sim()?.get_tax_rate(tax_type))
    }

    /// The tax rate of a cell of the taxes window ([`tax_type`]), in percent.
    pub fn tax_rate(&self, group: TaxGroup, wealth: Wealth) -> R<f32> {
        self.tax_rate_type(tax_type(group, wealth))
    }

    /// The total tax income.
    pub fn tax_income(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_tax_income())
    }

    /// The tax income of a raw tax type 0..=11.
    pub fn tax_income_type(&self, tax_type: i32) -> R<i64> {
        if !(0..TAX_TYPES as i32).contains(&tax_type) {
            return Err(format!("tax type {tax_type} is outside 0..{TAX_TYPES}"));
        }
        Ok(self.budget_sim()?.get_tax_income_by_type(tax_type))
    }

    /// The estimated income.
    pub fn est_income(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_est_income())
    }

    /// The estimated expenses.
    pub fn est_expenses(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_est_expenses())
    }

    /// Returns the total monthly income.
    pub fn monthly_income(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_total_monthly_income())
    }

    /// Returns the total monthly expense.
    pub fn monthly_expense(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_total_monthly_expense())
    }

    /// Returns the year-to-date income.
    pub fn ytd_income(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_ytd_income())
    }

    /// Returns the year-to-date expenses.
    pub fn ytd_expenses(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_ytd_expenses())
    }

    /// Returns the total amount borrowed.
    pub fn total_borrowed(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_total_borrowed())
    }

    /// Returns the total monthly bond payments.
    pub fn monthly_bond_payments(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_total_monthly_bond_payments())
    }

    /// Returns the current bond limit.
    pub fn bond_limit(&self) -> R<i64> {
        Ok(self.budget_sim()?.get_current_bond_limit())
    }

    /// Returns all outstanding loans.
    pub fn loans(&self) -> R<Vec<Loan>> {
        let mut v = Vec::new();
        self.budget_sim()?.get_all_loans(&mut v);
        Ok(v.into_iter().map(Loan::from).collect())
    }

    /// Returns the monthly payment for a loan of the given principal.
    pub fn monthly_payment_for_loan(&self, amount: i64) -> R<i64> {
        Ok(self.budget_sim()?.get_monthly_payment_for_loan(amount))
    }

    /// Returns the full cost of a loan of the given principal.
    pub fn full_cost_of_loan(&self, amount: i64) -> R<i64> {
        Ok(self.budget_sim()?.get_full_cost_of_loan(amount))
    }

    /// Returns the loan term in months.
    pub fn loan_time_in_months(&self) -> R<i32> {
        Ok(self.budget_sim()?.get_loan_time_in_months())
    }

    /// Reads the department with the given id as a [`Department`]; returns `Err` when the id has no department.
    pub fn department(&self, id: u32) -> R<Department> {
        let d = self
            .budget_sim()?
            .get_department_budget(id)
            .ok_or_else(|| format!("no department budget with id {id:#x}"))?;
        Ok(read_department(&*d))
    }

    /// Returns all budget groups, keyed by group id.
    pub fn budget_groups(&self) -> R<BTreeMap<u32, Group>> {
        let mut v = Vec::new();
        self.budget_sim()?.get_all_groups(&mut v);
        Ok(v.iter()
            .map(|g| {
                (
                    g.id,
                    Group {
                        name: g.name.as_str().to_string(),
                        total_expenses: g.total_expenses,
                        total_income: g.total_income,
                    },
                )
            })
            .collect())
    }

    /// Returns every department of every group, keyed by department id.
    pub fn departments(&self) -> R<BTreeMap<i32, Department>> {
        let sim = self.budget_sim()?;
        let mut groups = Vec::new();
        sim.get_all_groups(&mut groups);
        let mut out = BTreeMap::new();
        for g in &groups {
            let mut ds = Vec::new();
            sim.get_department_budgets_in_group(g.id, &mut ds);
            for d in &ds {
                out.insert(d.get_department_id(), read_department(&**d));
            }
        }
        Ok(out)
    }

    /// The budget snapshot.
    pub fn budget(&self) -> R<BudgetState> {
        let sim = self.budget_sim()?;
        let mut loans = Vec::new();
        sim.get_all_loans(&mut loans);
        Ok(BudgetState {
            funds: sim.get_total_funds(),
            min_allowable_funds: sim.get_min_allowable_funds(),
            tax_rates: (0..TAX_TYPES as i32).map(|t| sim.get_tax_rate(t)).collect(),
            tax_income: sim.get_tax_income(),
            tax_income_by_type: (0..TAX_TYPES as i32).map(|t| sim.get_tax_income_by_type(t)).collect(),
            ytd_income: sim.get_ytd_income(),
            ytd_expenses: sim.get_ytd_expenses(),
            est_income: sim.get_est_income(),
            est_expenses: sim.get_est_expenses(),
            monthly_income: sim.get_total_monthly_income(),
            monthly_expense: sim.get_total_monthly_expense(),
            yearly_income: sim.get_total_yearly_income(),
            yearly_expense: sim.get_total_yearly_expense(),
            total_borrowed: sim.get_total_borrowed(),
            monthly_bond_payments: sim.get_total_monthly_bond_payments(),
            bond_limit: sim.get_current_bond_limit(),
            bond_increment: sim.get_bond_increment(),
            loan_months: sim.get_loan_time_in_months(),
            loans: loans.into_iter().map(Loan::from).collect(),
            groups: self.budget_groups()?,
            departments: self.departments()?,
        })
    }
}

fn read_department(d: &dyn DepartmentBudgetInterface) -> Department {
    let mut name = av_iface::EngineString::from_str("");
    d.get_department_name(&mut name);
    Department {
        name: name.as_str().to_string(),
        group: d.get_budget_group(),
        fixed_funding: d.get_is_fixed_funding(),
        funding: d.get_funding_percentage().0,
        max_funding: d.get_max_allowed_funding_percentage().0,
        ideal_monthly_funding: d.get_ideal_monthly_funding(),
        total_expenses: d.get_total_expenses(),
        total_income: d.get_total_income(),
    }
}

impl Setup<'_> {
    /// Sets the funds to exactly `funds`.
    pub fn funds(&self, funds: i64) -> R<()> {
        City.budget_sim()?.set_total_funds(funds);
        Ok(())
    }

    /// Sets the tax rate on every tax type in the group ([`tax_types_of`]). `pct` is a percentage (9.0 = 9%).
    pub fn tax_rate(&self, group: TaxGroup, pct: f32) -> R<()> {
        let sim = City.budget_sim()?;
        for &t in tax_types_of(group) {
            sim.set_tax_rate(t, pct);
        }
        Ok(())
    }

    /// Sets the tax rate on one raw tax type, 0..=11. `pct` is a percentage (9.0 = 9%).
    pub fn tax_rate_type(&self, tax_type: i32, pct: f32) -> R<()> {
        if !(0..TAX_TYPES as i32).contains(&tax_type) {
            return Err(format!("tax type {tax_type} is outside 0..{TAX_TYPES}"));
        }
        City.budget_sim()?.set_tax_rate(tax_type, pct);
        Ok(())
    }

    /// Takes out a bond of `amount`. Returns `Err` when the simulator refuses it (over the limit).
    pub fn issue_bond(&self, amount: u32) -> R<()> {
        if City.budget_sim()?.issue_bond(amount) { Ok(()) } else { Err(format!("IssueBond({amount}) refused")) }
    }

    /// Sets the funding percentage of a department. `fraction` is in 0.0..=1.0 and is clamped to the department's maximum. It is ignored when the department's funding is fixed.
    /// The expense sliders in the budget window call this same method.
    pub fn department_funding(&self, id: u32, fraction: f32) -> R<()> {
        let d = City
            .budget_sim()?
            .get_department_budget(id)
            .ok_or_else(|| format!("no department budget with id {id:#x}"))?;
        d.set_funding_percentage(&Percentage(fraction), 0);
        Ok(())
    }
}
