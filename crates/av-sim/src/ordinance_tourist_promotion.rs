//! Tourist promotion ordinance: the income is the constant plus the factor times one department's total expenses.
//! Caches a handle to the global budget simulator.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Returns the class identifier for the tourist promotion ordinance.
pub const CLSID_ORDINANCE_TOURIST_PROMOTION: u32 = 0x62f6_e7cf;
/// The budget department this ordinance reads its expenses from.
pub const TOURIST_PROMOTION_DEPARTMENT: u32 = 0x8a41_6368;

/// OrdinanceTouristPromotion (sizeof 0xf0).
pub struct OrdinanceTouristPromotion {
    pub base: OrdinanceSimple,
    /// The budget simulator handle, held with an added reference count.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
}

impl OrdinanceTouristPromotion {
    /// The constructor for the base simple ordinance, with `budget_sim` set to empty.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base(), budget_sim: RefCell::new(None) })
    }
}

impl Drop for OrdinanceTouristPromotion {
    /// Releases the cached budget simulator handle, then runs the base drop.
    fn drop(&mut self) {
        self.budget_sim.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceTouristPromotion {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Delegates initialisation to the simple ordinance base.
    fn hook_init(&self) -> bool {
        self.base.init()
    }

    /// Releases the cached budget simulator handle, then shuts down the simple ordinance base.
    fn hook_shutdown(&self) -> bool {
        self.budget_sim.borrow_mut().take();
        self.base.shutdown()
    }

    /// Each simulation step stores the current monthly income, as returned by `GetCurrentMonthlyIncome`.
    fn hook_simulate(&self) -> bool {
        self.base.force_monthly_adjusted_income(Ordinance::get_current_monthly_income(self));
        true
    }

    /// If the cached budget simulator handle is empty, it is fetched from the global budget simulator; when none is available the constant is returned.
    /// Looks up the tourist promotion department's budget; if absent the constant is returned. Otherwise the income is the constant plus the total expenses of that department, converted to float, multiplied by the factor, truncated to a 64-bit integer, and added with wrapping arithmetic.
    fn hook_get_current_monthly_income(&self) -> i64 {
        if self.budget_sim.borrow().is_none() {
            let Some(b) = ctx().try_budget_sim() else { return self.base.get_monthly_constant_income() };
            *self.budget_sim.borrow_mut() = Some(b);
        }
        let budget = ctx().budget_sim();
        let dept = budget.get_department_budget(TOURIST_PROMOTION_DEPARTMENT);
        let constant = self.base.get_monthly_constant_income();
        let variable = match dept {
            Some(dept) => {
                let factor = self.base.get_monthly_income_factor();
                cvttss2si_i64(dept.get_total_expenses().to_f32_lossy() * factor)
            }
            None => 0,
        };
        constant.wrapping_add(variable)
    }

    /// Returns the class identifier for the tourist promotion ordinance.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_TOURIST_PROMOTION
    }
}

impl_ordinance_subclass!(OrdinanceTouristPromotion);
