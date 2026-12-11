//! Community CPR training ordinance: a simple ordinance type with its own empty destructor and class ID.
//! The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns this ordinance's class ID; read-only (const).
pub const CLSID_ORDINANCE_COMMUNITY_CPR_TRAINING: u32 = 0x00d0_723d;

plain_ordinance!(
    SC4OrdinanceCommunityCPRTraining,
    CLSID_ORDINANCE_COMMUNITY_CPR_TRAINING,
    "`cSC4OrdinanceCommunityCPRTraining::~cSC4OrdinanceCommunityCPRTraining()`, SC4OrdinanceCommunityCPRTraining.cpp:3: empty; the base's Drop follows.",
    "`cSC4OrdinanceCommunityCPRTraining::GetGZCLSID() const`."
);
