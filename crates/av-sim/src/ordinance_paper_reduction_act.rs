//! Paper Reduction Act ordinance: a simple ordinance type with its own CLSID and an empty destructor.
//! Shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns the class ID for this ordinance (`const`).
pub const CLSID_ORDINANCE_PAPER_REDUCTION_ACT: u32 = 0x22f6_e81b;

plain_ordinance!(
    SC4OrdinancePaperReductionAct,
    CLSID_ORDINANCE_PAPER_REDUCTION_ACT,
    "`cSC4OrdinancePaperReductionAct::~cSC4OrdinancePaperReductionAct()`, `SC4OrdinancePaperReductionAct.cpp:3`: empty; the base's Drop follows.",
    "`cSC4OrdinancePaperReductionAct::GetGZCLSID() const`."
);
