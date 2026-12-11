//! Youth curfew ordinance: a simple ordinance with its own empty destructor and CLSID.
//! The shared plumbing is in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Const accessor returning this ordinance's CLSID.
pub const CLSID_ORDINANCE_YOUTH_CURFEW: u32 = 0xc2bf_1dc5;

plain_ordinance!(
    SC4OrdinanceYouthCurfew,
    CLSID_ORDINANCE_YOUTH_CURFEW,
    "`cSC4OrdinanceYouthCurfew::~cSC4OrdinanceYouthCurfew()`, `SC4OrdinanceYouthCurfew.cpp:3`: empty; the base's Drop follows.",
    "`cSC4OrdinanceYouthCurfew::GetGZCLSID()` const."
);
