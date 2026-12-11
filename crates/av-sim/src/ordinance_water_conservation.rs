//! Water conservation ordinance, built on the simple-ordinance base type. It has an empty destructor and its own class ID. The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Const accessor returning this ordinance's class ID.
pub const CLSID_ORDINANCE_WATER_CONSERVATION: u32 = 0x02bf_1dfa;

plain_ordinance!(
    SC4OrdinanceWaterConservation,
    CLSID_ORDINANCE_WATER_CONSERVATION,
    "`cSC4OrdinanceWaterConservation::~cSC4OrdinanceWaterConservation()`, SC4OrdinanceWaterConservation.cpp:3: empty; the base's Drop follows.",
    "`cSC4OrdinanceWaterConservation::GetGZCLSID() const`."
);
