//! Tire recycling ordinance: a simple ordinance with an empty destructor and its own CLSID.
//! The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns the class identifier for this tire recycling ordinance.
pub const CLSID_ORDINANCE_TIRE_RECYCLING: u32 = 0xc2f6_e81f;

plain_ordinance!(
    SC4OrdinanceTireRecycling,
    CLSID_ORDINANCE_TIRE_RECYCLING,
    "`cSC4OrdinanceTireRecycling::~cSC4OrdinanceTireRecycling()`, SC4OrdinanceTireRecycling.cpp:3: empty; the base's Drop follows.",
    "`cSC4OrdinanceTireRecycling::GetGZCLSID()` const."
);
