//! Junior sports league ordinance: the income follows the total expenses of one department.
//! A field caches the city's park manager; it is acquired but never used.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Class identifier of the junior sports league ordinance.
pub const CLSID_ORDINANCE_JUNIOR_SPORTS_LEAGUE: u32 = 0x815b_4cef;
/// The department whose budget this ordinance reads.
pub const JUNIOR_SPORTS_LEAGUE_DEPARTMENT: u32 = 0x8a42_60a6;

/// OrdinanceJuniorSportsLeague (sizeof 0xf0).
pub struct OrdinanceJuniorSportsLeague {
    pub base: OrdinanceSimple,
    /// The city's park manager, taken from the city and given an added reference.
    pub park_manager: RefCell<Option<Rc<dyn ParkManagerInterface>>>,
}

impl OrdinanceJuniorSportsLeague {
    /// The constructor: builds the base simple ordinance, and `park_manager` starts out as None.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base(), park_manager: RefCell::new(None) })
    }

    /// The block `GetCurrentMonthlyIncome` and `CheckConditions` open with: `park_manager` is null and
    /// the city is set:
    /// `park_manager` is the city's park manager (the new one with an added reference, the old one
    /// released).
    fn take_park_manager(&self) {
        if self.park_manager.borrow().is_some() {
            return;
        }
        let Some(city) = ctx().try_city() else { return };
        let pm = city.get_park_manager();
        if pm.is_some() {
            *self.park_manager.borrow_mut() = pm;
        }
    }

    /// `SL::spBudgetSim->GetDepartmentBudget(0x8a4260a6)->GetTotalExpenses()` (slots 27 and 15,
    /// neither checked for null).
    fn department_expenses() -> i64 {
        let budget = ctx().budget_sim();
        let dept = budget
            .get_department_budget(JUNIOR_SPORTS_LEAGUE_DEPARTMENT)
            .expect("department 0x8a4260a6 is null (the original crashes)");
        dept.get_total_expenses()
    }
}

impl Drop for OrdinanceJuniorSportsLeague {
    /// Releases the cached park manager, then runs the base ordinance's drop.
    fn drop(&mut self) {
        self.park_manager.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceJuniorSportsLeague {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Releases the cached park manager, then performs the simple ordinance shutdown.
    fn hook_shutdown(&self) -> bool {
        self.park_manager.borrow_mut().take();
        self.base.shutdown()
    }

    /// First handles the park manager block.
    /// Income is the department's total expenses converted to float, multiplied by the factor, with the constant added (converted to float first), and truncated to a 64-bit integer.
    fn hook_get_current_monthly_income(&self) -> i64 {
        self.take_park_manager();
        let constant = self.base.get_monthly_constant_income().to_f32_lossy();
        let factor = self.base.get_monthly_income_factor();
        let expenses = Self::department_expenses();
        cvttss2si_i64(expenses.to_f32_lossy() * factor + constant)
    }

    /// Conditions require the park manager block, the base ordinance's conditions, and the department's total expenses to be non-zero.
    fn hook_check_conditions(&self) -> bool {
        self.take_park_manager();
        if !self.base.check_conditions() {
            return false;
        }
        Self::department_expenses() != 0
    }

    /// Returns the class identifier of this ordinance.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_JUNIOR_SPORTS_LEAGUE
    }
}

impl_ordinance_subclass!(OrdinanceJuniorSportsLeague);
