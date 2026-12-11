//! Mandatory smoke detectors ordinance: a simple ordinance with its own empty destructor and class ID.
//! The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Class ID that identifies this ordinance type.
pub const CLSID_ORDINANCE_MANDATORY_SMOKE_DETECTORS: u32 = 0x62bf_1daa;

plain_ordinance!(
    SC4OrdinanceMandatorySmokeDetectors,
    CLSID_ORDINANCE_MANDATORY_SMOKE_DETECTORS,
    "`cSC4OrdinanceMandatorySmokeDetectors::~cSC4OrdinanceMandatorySmokeDetectors()`, `SC4OrdinanceMandatorySmokeDetectors.cpp:3`: empty; the base's Drop follows.",
    "`cSC4OrdinanceMandatorySmokeDetectors::GetGZCLSID()` const."
);
