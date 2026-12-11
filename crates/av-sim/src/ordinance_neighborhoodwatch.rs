//! Neighborhood Watch ordinance: available once the city has a police station.
//! Caches the police simulator handle (`SL::spPoliceSim`) in a dedicated field.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::{OrdinanceHooks, impl_ordinance_subclass};
use crate::ordinance_simple::OrdinanceSimple;

/// Const accessor that returns this ordinance's class identifier.
pub const CLSID_ORDINANCE_NEIGHBORHOOD_WATCH: u32 = 0x62bf_1db9;

/// OrdinanceNeighborhoodWatch (sizeof 0xf0).
pub struct OrdinanceNeighborhoodWatch {
    pub base: OrdinanceSimple,
    /// A reference-counted handle to the police simulator, shared with the rest of the game.
    pub police_sim: RefCell<Option<Rc<dyn PoliceSimulatorInterface>>>,
}

impl OrdinanceNeighborhoodWatch {
    /// The constructor: sets up the base ordinance, with no police simulator yet.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OrdinanceSimple::new_base(), police_sim: RefCell::new(None) })
    }
}

impl Drop for OrdinanceNeighborhoodWatch {
    /// Destructor: releases the cached police simulator handle, then runs the base type's drop.
    fn drop(&mut self) {
        self.police_sim.borrow_mut().take();
    }
}

impl OrdinanceHooks for OrdinanceNeighborhoodWatch {
    fn base(&self) -> &OrdinanceSimple {
        &self.base
    }
    fn as_ordinance(&self) -> &dyn Ordinance {
        self
    }

    /// Caches `SL::spPoliceSim` on first use when it is not yet cached and the global is set.
    /// Returns false if the simple ordinance check fails or no police simulator is cached.
    /// Otherwise returns whether the police station count is non-zero.
    fn hook_check_conditions(&self) -> bool {
        if self.police_sim.borrow().is_none()
            && let Some(p) = ctx().try_police_sim()
        {
            *self.police_sim.borrow_mut() = Some(p);
        }
        if !self.base.check_conditions() {
            return false;
        }
        let Some(police) = self.police_sim.borrow().clone() else { return false };
        police.get_police_station_count() != 0
    }

    /// Const accessor that returns this ordinance's class identifier.
    fn hook_get_gzclsid(&self) -> u32 {
        CLSID_ORDINANCE_NEIGHBORHOOD_WATCH
    }
}

impl_ordinance_subclass!(OrdinanceNeighborhoodWatch);
