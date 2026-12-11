//! Ordinance for vehicle emission standards, built on the simple ordinance type with its own empty destructor and class ID.
//! The shared plumbing lives in `ordinance_carpool_incentive.rs`.

use std::rc::Rc;

use av_iface::*;

use crate::ordinance_carpool_incentive::plain_ordinance;

/// Returns the class ID for this ordinance (read-only accessor).
pub const CLSID_ORDINANCE_VEHICLE_EMISSION_STANDARD: u32 = 0xc2bf_1e04;

plain_ordinance!(
    SC4OrdinanceVehicleEmissionStandard,
    CLSID_ORDINANCE_VEHICLE_EMISSION_STANDARD,
    "`cSC4OrdinanceVehicleEmissionStandard::~cSC4OrdinanceVehicleEmissionStandard()`, `SC4OrdinanceVehicleEmissionStandard.cpp:3`: empty; the base's `Drop` follows.",
    "`cSC4OrdinanceVehicleEmissionStandard::GetGZCLSID() const`."
);
