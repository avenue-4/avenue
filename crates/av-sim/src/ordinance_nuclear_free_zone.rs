//! Nuclear free zone ordinance: a simple ordinance with its own (empty) destructor and class ID. The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns this ordinance's class ID (`const`).
pub const CLSID_ORDINANCE_NUCLEAR_FREE_ZONE: u32 = 0xe0d0_722e;

plain_ordinance!(
    SC4OrdinanceNuclearFreeZone,
    CLSID_ORDINANCE_NUCLEAR_FREE_ZONE,
    "`cSC4OrdinanceNuclearFreeZone::~cSC4OrdinanceNuclearFreeZone()`, `SC4OrdinanceNuclearFreeZone.cpp:3`: empty; the base's Drop follows.",
    "`cSC4OrdinanceNuclearFreeZone::GetGZCLSID() const`."
);
