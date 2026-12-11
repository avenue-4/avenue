//! Landfill gas recovery ordinance: its income follows landfill usage, and it needs landfill in use and a power plant of type 3.
//! Caches the landfill developer and power simulator handles at init.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, cvttss2si_i64, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;
use framework::cast::*;

/// Returns this ordinance's class ID.
pub const CLSID_ORDINANCE_LANDFILL_GAS_RECOVERY: u32 = 0x22f6_e80c;
/// The power-source type counted by the condition check is `3`, the landfill gas plant type.
pub const LANDFILL_GAS_POWER_SOURCE_TYPE: u32 = 3;

/// OrdinanceLandfillGasRecovery (sizeof 0xf8).
pub struct OrdinanceLandfillGasRecovery {
    pub base: OrdinanceSimple,
    /// A counted (shared) reference to the landfill developer.
    pub landfill_developer: RefCell<Option<Rc<dyn LandfillDeveloperInterface>>>,
    /// A counted (shared) reference to the power simulator.
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
}

impl OrdinanceLandfillGasRecovery {
    /// Constructor. Creates the base ordinance state, with `landfill_developer` and `power_sim`
    /// both unset.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            base: OrdinanceSimple::new_base(),
            landfill_developer: RefCell::new(None),
            power_sim: RefCell::new(None),
        })
    }

    /// Queries the landfill developer's usage through `landfill_developer`, with both outputs
    /// zeroed first; the second output is the one used. `landfill_developer` is dereferenced
    /// without a check.
    fn landfill_usage(&self) -> u32 {
        let dev = self.landfill_developer.borrow().clone().expect("+0xe8 is null (the original crashes)");
        let (mut a, mut b) = (0u32, 0u32);
        dev.get_landfill_usage(&mut a, &mut b);
        b
    }
}

impl Drop for OrdinanceLandfillGasRecovery {
    /// Drop releases the power simulator handle, then the landfill developer handle, then the base ordinance's resources.
    fn drop(&mut self) {
        self.power_sim.borrow_mut().take();
        self.landfill_developer.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceLandfillGasRecovery {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Init stores the power simulator and landfill developer handles, taking a reference on each new handle and releasing the old one when it changes, then runs the base ordinance's Init.
    fn hook_init(&self) -> bool {
        *self.power_sim.borrow_mut() = ctx().try_power_sim();
        *self.landfill_developer.borrow_mut() = ctx().try_landfill_developer();
        self.base.init()
    }

    /// Shutdown releases the power simulator handle, then the landfill developer handle, then runs the base ordinance's Shutdown.
    fn hook_shutdown(&self) -> bool {
        self.power_sim.borrow_mut().take();
        self.landfill_developer.borrow_mut().take();
        self.base.shutdown()
    }

    /// Simulate stores the current monthly income in the income field.
    fn hook_simulate(&self) -> bool {
        self.base.force_monthly_adjusted_income(Ordinance::get_current_monthly_income(self));
        true
    }

    /// Initialises first if the landfill developer handle is not yet set.
    /// Income is the landfill usage (u32) times a factor, plus a constant, computed in f32 and truncated to a 64-bit integer.
    fn hook_get_current_monthly_income(&self) -> i64 {
        if self.landfill_developer.borrow().is_none() {
            Ordinance::init(self);
        }
        let usage = self.landfill_usage();
        let constant = self.base.get_monthly_constant_income().to_f32_lossy();
        cvttss2si_i64(usage.to_f32_lossy() * self.base.get_monthly_income_factor() + constant)
    }

    /// Initialises first if the landfill developer or power simulator handle is not yet set.
    /// Returns false when landfill usage is 0 or the power simulator counts no plant of type 3; otherwise defers to the base ordinance's condition check.
    fn hook_check_conditions(&self) -> bool {
        if self.landfill_developer.borrow().is_none() || self.power_sim.borrow().is_none() {
            Ordinance::init(self);
        }
        if self.landfill_usage() == 0 {
            return false;
        }
        let power = self.power_sim.borrow().clone().expect("+0xf0 is null (the original crashes)");
        if power.get_power_plant_count_by_type(PowerSimulator_PowerSourceType(LANDFILL_GAS_POWER_SOURCE_TYPE)) <= 0 {
            return false;
        }
        self.base.check_conditions()
    }

    /// Hook returning this ordinance's class ID.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_LANDFILL_GAS_RECOVERY
    }
}

impl_ordinance_subclass!(OrdinanceLandfillGasRecovery);

#[cfg(test)]
mod tests;
