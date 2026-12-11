//! Trash presort ordinance: its income is a constant plus a factor times one department's total expenses, and it is only available once the recycling centers have an effect.
//! Caches the pollution simulator and the budget simulator handles.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Returns this ordinance's class ID (const).
pub const CLSID_ORDINANCE_TRASH_PRESORT: u32 = 0x42bf_1e18;
/// The department budget key used for this ordinance's income: `0x6a42_a8f5`.
pub const TRASH_PRESORT_DEPARTMENT: u32 = 0x6a42_a8f5;

/// OrdinanceTrashPresort (sizeof 0xf8).
pub struct OrdinanceTrashPresort {
    pub base: OrdinanceSimple,
    /// Shared reference to the pollution simulator, with its reference count increased.
    pub pollution_sim: RefCell<Option<Rc<dyn PollutionSimulatorInterface>>>,
    /// Shared reference to the budget simulator, with its reference count increased.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
}

impl OrdinanceTrashPresort {
    /// The inlined constructor: calls `OrdinanceSimple::new_base()`, with `pollution_sim` and
    /// `budget_sim` set to null.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            base: OrdinanceSimple::new_base(),
            pollution_sim: RefCell::new(None),
            budget_sim: RefCell::new(None),
        })
    }
}

impl Drop for OrdinanceTrashPresort {
    /// Drop: releases the budget simulator handle, then the pollution simulator handle, then the base class's cleanup.
    fn drop(&mut self) {
        self.budget_sim.borrow_mut().take();
        self.pollution_sim.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceTrashPresort {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Init is delegated to the base simple-ordinance init.
    fn hook_init(&self) -> bool {
        self.base.init()
    }

    /// Shutdown: releases the pollution simulator handle, then the budget simulator handle, then delegates to the base shutdown.
    fn hook_shutdown(&self) -> bool {
        self.pollution_sim.borrow_mut().take();
        self.budget_sim.borrow_mut().take();
        self.base.shutdown()
    }

    /// Simulate records the current monthly income on each step.
    fn hook_simulate(&self) -> bool {
        self.base.force_monthly_adjusted_income(Ordinance::get_current_monthly_income(self));
        true
    }

    /// If the budget simulator handle is null, it is fetched from the global if one is set; if there is still none, the constant income is returned.
    /// Otherwise the trash presort department's budget is queried. A null budget gives the constant. Otherwise the result is the constant plus `(i64)((f32)total_expenses * factor)`, truncated to `i64` and added with wrapping arithmetic.
    fn hook_get_current_monthly_income(&self) -> i64 {
        if self.budget_sim.borrow().is_none() {
            let Some(b) = ctx().try_budget_sim() else { return self.base.get_monthly_constant_income() };
            *self.budget_sim.borrow_mut() = Some(b);
        }
        let budget = self.budget_sim.borrow().clone().expect("+0xf0");
        let dept = budget.get_department_budget(TRASH_PRESORT_DEPARTMENT);
        let constant = self.base.get_monthly_constant_income();
        let variable = match dept {
            Some(dept) => {
                let factor = self.base.get_monthly_income_factor();
                cvttss2si_i64(dept.get_total_expenses().to_f32_lossy() * factor)
            }
            None => 0,
        };
        variable.wrapping_add(constant)
    }

    /// Caches the pollution simulator when the handle is null and the global is set.
    /// Returns false if the simple-ordinance conditions fail or no pollution simulator is cached. Otherwise returns whether the recycling center effect times `100.0` is greater than `0.0`; NaN yields false.
    fn hook_check_conditions(&self) -> bool {
        if self.pollution_sim.borrow().is_none()
            && let Some(p) = ctx().try_pollution_sim()
        {
            *self.pollution_sim.borrow_mut() = Some(p);
        }
        if !self.base.check_conditions() {
            return false;
        }
        let Some(pollution) = self.pollution_sim.borrow().clone() else { return false };
        pollution.get_recycling_center_effect().0 * 100.0f32 > 0.0f32
    }

    /// Returns this ordinance's class ID.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_TRASH_PRESORT
    }
}

impl_ordinance_subclass!(OrdinanceTrashPresort);
