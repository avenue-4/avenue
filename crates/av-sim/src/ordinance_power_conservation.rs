//! Power conservation ordinance: a simple ordinance with an empty destructor and its own CLSID. The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns the class ID for this ordinance. Read-only.
pub const CLSID_ORDINANCE_POWER_CONSERVATION: u32 = 0x82b9_999b;

plain_ordinance!(
    SC4OrdinancePowerConservation,
    CLSID_ORDINANCE_POWER_CONSERVATION,
    "`cSC4OrdinancePowerConservation::~cSC4OrdinancePowerConservation()`, `SC4OrdinancePowerConservation.cpp`:3: empty; the base's Drop follows.",
    "`cSC4OrdinancePowerConservation::GetGZCLSID()` const."
);
