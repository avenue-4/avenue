//! The monthly income of this pro-reading campaign ordinance follows the full expenses of two education line items.
//! It caches the budget simulator handle at offset 0xe8.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Class ID identifying the pro-reading campaign ordinance.
pub const CLSID_ORDINANCE_PRO_READING_CAMPAIGN: u32 = 0xe0d0_7233;
/// The department budget ID.
pub const PRO_READING_DEPARTMENT: u32 = 0x0918_8f4c;
/// The first education line item ID.
pub const PRO_READING_LINE_ITEM_1: u32 = 0x0319_0000;
/// The second education line item ID.
pub const PRO_READING_LINE_ITEM_2: u32 = 0x0034_a000;

/// OrdinanceProReadingCampaign (sizeof 0xf0).
pub struct OrdinanceProReadingCampaign {
    pub base: OrdinanceSimple,
    /// Holds a reference-counted handle to the budget simulator.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
}

impl OrdinanceProReadingCampaign {
    /// The inlined constructor: calls `OrdinanceSimple::new_base()`, with `budget_sim` set
    /// to null.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base(), budget_sim: RefCell::new(None) })
    }
}

impl Drop for OrdinanceProReadingCampaign {
    /// Releases the cached budget simulator handle at offset 0xe8, then runs the base type's drop.
    fn drop(&mut self) {
        self.budget_sim.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceProReadingCampaign {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Releases the cached budget simulator handle at offset 0xe8, then runs the base ordinance's shutdown.
    fn hook_shutdown(&self) -> bool {
        self.budget_sim.borrow_mut().take();
        self.base.shutdown()
    }

    /// Caches the budget simulator handle at offset 0xe8, then reads the global budget simulator (`spBudgetSim`, not null-checked).
    /// Reads the budget for `PRO_READING_DEPARTMENT` and sums the full expenses of the line items `PRO_READING_LINE_ITEM_1` and `PRO_READING_LINE_ITEM_2` using wrapping i64 addition. A missing line item contributes 0.
    /// The result is `(i64)((float)sum * factor + (float)constant)`, computed in f32 and truncated toward zero.
    fn hook_get_current_monthly_income(&self) -> i64 {
        if self.budget_sim.borrow().is_none()
            && let Some(b) = ctx().try_budget_sim()
        {
            *self.budget_sim.borrow_mut() = Some(b);
        }
        let budget = ctx().budget_sim();
        let mut sum: i64 = 0;
        if let Some(dept) = budget.get_department_budget(PRO_READING_DEPARTMENT) {
            if let Some(item) = dept.get_line_item(PRO_READING_LINE_ITEM_1) {
                sum = item.get_full_expenses();
            }
            if let Some(item) = dept.get_line_item(PRO_READING_LINE_ITEM_2) {
                sum = sum.wrapping_add(item.get_full_expenses());
            }
        }
        let constant = self.base.get_monthly_constant_income().to_f32_lossy();
        cvttss2si_i64(sum.to_f32_lossy() * self.base.get_monthly_income_factor() + constant)
    }

    /// Returns the class ID identifying this ordinance.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_PRO_READING_CAMPAIGN
    }
}

impl_ordinance_subclass!(OrdinanceProReadingCampaign);
