//! Clean air ordinance: a simple ordinance with an empty destructor and its own CLSID.
//! The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns the class ID for the clean air ordinance.
pub const CLSID_ORDINANCE_CLEAN_AIR: u32 = 0xa2bf_1e43;

plain_ordinance!(
    SC4OrdinanceCleanAir,
    CLSID_ORDINANCE_CLEAN_AIR,
    "`cSC4OrdinanceCleanAir::~cSC4OrdinanceCleanAir()`, `SC4OrdinanceCleanAir.cpp:3`: empty; the base's `Drop` follows.",
    "`cSC4OrdinanceCleanAir::GetGZCLSID() const`."
);
