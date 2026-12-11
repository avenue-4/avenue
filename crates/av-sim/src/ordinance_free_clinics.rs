//! The income follows the full expenses of one health line item. The field holds a shared handle (`Rc`) to the budget simulator, set on the first `GetCurrentMonthlyIncome` call and dropped on shutdown.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Returns the class ID of the free clinics ordinance.
pub const CLSID_ORDINANCE_FREE_CLINICS: u32 = 0x40d0_7236;
/// The department budget from which the monthly income is read.
pub const FREE_CLINICS_DEPARTMENT: u32 = 0x0918_8f42;
/// The line item within that department whose expenses drive the income.
pub const FREE_CLINICS_LINE_ITEM: u32 = 0x0311_0000;

/// OrdinanceFreeClinics (sizeof 0xf0).
pub struct OrdinanceFreeClinics {
    pub base: OrdinanceSimple,
    /// Holds a reference-counted pointer to the budget simulator, shared with the rest of the
    /// game and incremented when the reference is taken.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
}

impl OrdinanceFreeClinics {
    /// Creates the clinic with no budget simulator attached yet.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base(), budget_sim: RefCell::new(None) })
    }
}

impl Drop for OrdinanceFreeClinics {
    /// Drop releases the cached budget-simulator handle, then drops the base ordinance.
    fn drop(&mut self) {
        self.budget_sim.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceFreeClinics {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Init delegates to the simple ordinance's init.
    fn hook_init(&self) -> bool {
        self.base.init()
    }

    /// Shutdown releases the cached budget-simulator handle, then runs the simple ordinance's shutdown.
    fn hook_shutdown(&self) -> bool {
        self.budget_sim.borrow_mut().take();
        self.base.shutdown()
    }

    /// Returns the monthly income. On the first call, if the cached handle is unset and the global budget simulator is available, the handle is cached.
    /// The global budget simulator is then used directly, with no null check, to get the department budget and its line item. The full expenses of that line item are read, or treated as zero if either lookup yields nothing.
    /// The income is the expenses scaled by a factor plus a constant, computed in single precision and truncated to a 64-bit integer.
    fn hook_get_current_monthly_income(&self) -> i64 {
        if self.budget_sim.borrow().is_none()
            && let Some(b) = ctx().try_budget_sim()
        {
            *self.budget_sim.borrow_mut() = Some(b);
        }
        let budget = ctx().budget_sim();
        let expenses = match budget.get_department_budget(FREE_CLINICS_DEPARTMENT) {
            Some(dept) => match dept.get_line_item(FREE_CLINICS_LINE_ITEM) {
                Some(item) => item.get_full_expenses().to_f32_lossy(),
                None => 0.0,
            },
            None => 0.0,
        };
        let constant = self.base.get_monthly_constant_income().to_f32_lossy();
        cvttss2si_i64(expenses * self.base.get_monthly_income_factor() + constant)
    }

    /// Returns the class ID of the free clinics ordinance.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_FREE_CLINICS
    }
}

impl_ordinance_subclass!(OrdinanceFreeClinics);
