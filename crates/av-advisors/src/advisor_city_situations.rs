//! The My Sim situations advisor: embeds `AdvisorBase`; the vtable slots are the base's virtual calls.

use av_api::prelude::ctx;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface};

use crate::advisor::{ADVICE_FLAG_ACTIVE, AdvisorBase};

pub const CLSID_ADVISOR_CITY_SITUATIONS: u32 = 0x4be3_72cd;
/// The situation flag bit that the advisor's update checks for the player's simulation advice.
pub const SITUATION_FLAG_MY_SIM: i32 = 0x20;

/// AdvisorCitySituations (sizeof 0x148).
pub struct AdvisorCitySituations {
    me: Weak<AdvisorCitySituations>,
    pub base: AdvisorBase,
}

impl AdvisorCitySituations {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), base: AdvisorBase::new() })
    }

    /// Message handling is delegated to the base advisor.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(self, msg)
    }

    /// Sets the flag at offset 0x141 to 1, then runs the base advisor's init.
    pub fn init(&self, index: i32) -> bool {
        self.base.update_variables_pending.set(true);
        self.base.init(self, index)
    }

    /// Delegates shutdown to the base advisor.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown(self)
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_CITY_SITUATIONS
    }

    /// Does nothing without a My Sim agent simulator. If the panel has an active sim, activates its Lua context.
    /// Then, for each advice in the list (size read once) that is a city situation advice with flag 0x20 set: if its trigger holds, records its index in the active map and runs activation; otherwise removes it from the map if present and runs deactivation.
    pub fn update_my_sim_advices(&self) {
        let city = ctx().city();
        let Some(agents) = city.get_my_sim_agent_simulator() else { return };
        let mut idx = 0i32;
        if let Some(sim) = agents.get_active_ui_panel_sim(&mut idx) {
            sim.activate_lua_context();
        }
        let adv = &self.base.base;
        let n = adv.advices.borrow().len().trunc::<i32>();
        let mut i = 0i32;
        while i < n {
            let a = adv.advices.borrow()[i.wrap::<usize>()].advice.clone();
            let Some(a) = a else {
                i += 1;
                continue;
            };
            let cs = a.as_city_situation_advice();
            if let Some(cs) = cs.as_ref()
                && i32::from(cs.get_situation_flags().trunc::<u8>()) & SITUATION_FLAG_MY_SIM != 0
            {
                if a.get_trigger() {
                    adv.current.borrow_mut().insert(AdviceKey::new(a.clone()), i);
                    adv.on_advice_activation(self, i.wrap::<usize>());
                } else {
                    adv.current.borrow_mut().remove(&AdviceKey::new(a.clone()));
                    adv.on_advice_deactivation(i.wrap::<usize>());
                }
            }
            drop(cs);
            i += 1;
        }
    }

    /// Returns false for a null advice or one without flag 2. Otherwise returns true; if the advice is in the active map with a valid index (checked against the list's size), removes it and runs deactivation.
    /// Unlike the base advisor, an advice outside the map is handled safely rather than being undefined behaviour.
    pub fn retire_advice(&self, a: Option<&Rc<dyn AdviceInterface>>) -> bool {
        let Some(a) = a else { return false };
        if !a.check_flags(ADVICE_FLAG_ACTIVE) {
            return false;
        }
        let adv = &self.base.base;
        let key = AdviceKey::new(a.clone());
        let Some(idx) = adv.current.borrow().get(&key).copied() else { return true };
        let len = adv.advices.borrow().len() as u64;
        if i64::from(idx).cast_unsigned() >= len {
            return true;
        }
        adv.current.borrow_mut().remove(&key);
        adv.on_advice_deactivation(idx.wrap::<usize>());
        true
    }
}

/// Teardown is delegated to the base advisor's destructor.
impl Drop for AdvisorCitySituations {
    fn drop(&mut self) {
        self.base.drop_d2();
    }
}

impl MessageTarget2Interface for AdvisorCitySituations {
    /// Forwards the message to the base advisor's handler via the embedded subobject at offset 0x20.
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorCitySituations::do_message(self, msg)
    }
}

impl crate::advisor::AdvisorClass for AdvisorCitySituations {
    /// Uses the base advisor's daily simulation.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Uses the base advisor's monthly simulation.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    // Variable updates use the base advisor's default; the My Sim advice update is overridden here.
    fn update_my_sim_advices(&self) {
        AdvisorCitySituations::update_my_sim_advices(self);
    }
}

// Exposes the base advisor's COM interfaces for serialization and advising.
crate::advisor::advisor_interfaces!(AdvisorCitySituations, base.base, retire_advice);
