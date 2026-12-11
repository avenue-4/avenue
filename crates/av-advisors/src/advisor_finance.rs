//! Finance advisor, built on [`AdvisorBase`] (see `advisor.rs`). The base calls this type's `update_variables`, `simulate_day` and `simulate_month` as overridable hooks.

use av_api::msg::{self, match_msg};
use av_api::prelude::ctx;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface};

use crate::advisor::{AdvisorBase, AdvisorClass, OCCUPANT_TYPE_BUILDING};

/// Class ID of the finance advisor component.
pub const CLSID_ADVISOR_FINANCE: u32 = 0xaa52_92d7;

/// The names of the 12 tax rates that `update_variables` publishes, in the order of GetTaxRate(0..11).
pub const TAX_RATE_GLOBALS: [&str; 12] = [
    "g_tax_rate_r_low",
    "g_tax_rate_r_med",
    "g_tax_rate_r_high",
    "g_tax_rate_cs_low",
    "g_tax_rate_cs_med",
    "g_tax_rate_cs_high",
    "g_tax_rate_co_med",
    "g_tax_rate_co_high",
    "g_tax_rate_i_resource",
    "g_tax_rate_i_dirty",
    "g_tax_rate_i_manufacturing",
    "g_tax_rate_i_hightech",
];

/// AdvisorFinance (sizeof 0x148).
pub struct AdvisorFinance {
    me: Weak<AdvisorFinance>,
    pub base: AdvisorBase,
}

impl AdvisorFinance {
    /// Constructs a finance advisor.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), base: AdvisorBase::new() })
    }

    /// Publishes the budget and neighbour figures to the advisor system as global values via `SetGlobalValue`.
    /// Integer figures are converted from i64 to f64. Tax rates, which are f32 from `GetTaxRate`, are widened to f64.
    pub fn update_variables(&self) {
        let sys = ctx().advisor_system();
        let b = ctx().budget_sim();
        sys.set_global_value("g_funds", b.get_total_funds().to_f64_lossy());
        sys.set_global_value("g_income_monthly", b.get_total_monthly_income().to_f64_lossy());
        sys.set_global_value("g_expense_monthly", b.get_total_monthly_expense().to_f64_lossy());
        for (i, name) in TAX_RATE_GLOBALS.iter().enumerate() {
            let r: f32 = b.get_tax_rate(i.trunc::<i32>());
            sys.set_global_value(name, f64::from(r));
        }
        sys.set_global_value("g_tax_income", b.get_tax_income().to_f64_lossy());
        sys.set_global_value("g_borrowed", b.get_total_borrowed().to_f64_lossy());
        sys.set_global_value("g_borrowing_limit", b.get_current_borrowing_limit().to_f64_lossy());
        sys.set_global_value("g_bond_payments_monthly", b.get_total_monthly_bond_payments().to_f64_lossy());
        let n = ctx().neighbors_sim();
        sys.set_global_value("g_nd_income", n.get_total_monthly_neighbor_deal_income().to_f64_lossy());
        sys.set_global_value("g_nd_expense", n.get_total_monthly_neighbor_deal_expense().to_f64_lossy());
    }

    /// Handles building-occupant messages (0x99ef1142 or 0x99ef1143): if the pending-update flag is clear, posts a self-update with zero arguments, then sets the flag.
    /// Message 0xca8f3db6 clears the flag.
    /// Every message then goes to the base advisor's handler. The messages above return true, and all others return the base's result.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let handled = match_msg!(msg {
            msg::OccupantInserted(m) => self.on_building_changed(m.occupant),
            msg::OccupantRemoved(m) => self.on_building_changed(m.occupant),
            msg::AdvisorSelfUpdate(_) => {
                self.base.value_144.set(0);
                true
            }
            _ => false,
        });
        if !handled {
            return self.base.do_message(self, msg);
        }
        self.base.do_message(self, msg);
        true
    }

    /// Handles message cases 0x99ef1142 and 0x99ef1143: a building (its type from `get_type`, the
    /// occupant passed in as `occupant` with no null test) posts the self-update when none is
    /// pending; sets bit 1 of its flags.
    fn on_building_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() == OCCUPANT_TYPE_BUILDING {
            if self.base.value_144.get() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.base.value_144.set(self.base.value_144.get() | 1);
        }
        true
    }

    /// Sets a state flag to 1, then initialises the base advisor.
    pub fn init(&self, index: i32) -> bool {
        self.base.update_variables_pending.set(true);
        self.base.init(self, index)
    }

    /// Shuts down by delegating to the base advisor.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown(self)
    }

    /// Returns the finance advisor's class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_FINANCE
    }
}

/// Restores base-class dispatch before the base advisor is torn down.
impl Drop for AdvisorFinance {
    fn drop(&mut self) {
        self.base.drop_d2();
    }
}

impl MessageTarget2Interface for AdvisorFinance {
    /// Message handler reached through the embedded base subobject.
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorFinance::do_message(self, msg)
    }
}

impl AdvisorClass for AdvisorFinance {
    /// Daily simulation step, delegating to the base advisor.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly simulation step, delegating to the base advisor.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Virtual hook through which the base advisor calls `update_variables`.
    fn update_variables(&self) {
        AdvisorFinance::update_variables(self);
    }
}

// Exposes the base's COM interfaces, Serializable and AdvisorInterface, for this type.
crate::advisor::advisor_interfaces!(AdvisorFinance, base.base);

#[cfg(test)]
mod tests_update_variables;
