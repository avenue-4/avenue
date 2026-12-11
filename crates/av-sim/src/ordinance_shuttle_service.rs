//! Ordinance with no state beyond a simple ordinance: its destructor does nothing and it has its own class ID. The shared logic lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns this ordinance's class ID, a constant value.
pub const CLSID_ORDINANCE_SHUTTLE_SERVICE: u32 = 0xa2bf_1de5;

plain_ordinance!(
    SC4OrdinanceShuttleService,
    CLSID_ORDINANCE_SHUTTLE_SERVICE,
    "`cSC4OrdinanceShuttleService::~cSC4OrdinanceShuttleService()`, `SC4OrdinanceShuttleService.cpp:3`: empty; the base's Drop follows.",
    "`cSC4OrdinanceShuttleService::GetGZCLSID()` const."
);
