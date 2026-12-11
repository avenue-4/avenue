//! `CLASSES`: the CLSIDs of this crate's classes and their `COM_Create<Class>` factories, i.e. the entries registered with the COM director at startup (the same list the avenue com/ tables register).
//! For the test facade (`World::builder().classes(av_sim::CLASSES)`, docs/CONTRACT-TESTS.md); the game does not read it.

use std::rc::Rc;

use framework::Object;
use framework::class_registry::ComClass;

/// (CLSID, `COM_Create<Class>`), in avenue's table order.
pub const CLASSES: &[ComClass] = &[
    // Factory for the lot class: creates a default-initialised [`LotImpl`](crate::lot::LotImpl).
    ComClass::new(0xc9bd5d4a, || -> Rc<dyn Object> { crate::lot::LotImpl::new_default() }),
    ComClass::new(0xe990be01, || -> Rc<dyn Object> { crate::budget_simulator::BudgetSimulator::new() }),
    ComClass::new(0x8990c080, || -> Rc<dyn Object> { crate::commercial_simulator::CommercialSimulator::new_default() }),
    ComClass::new(0xaa313c9f, || -> Rc<dyn Object> { crate::department_budget::LineItem::new() }),
    ComClass::new(0xa2bf1ddc, || -> Rc<dyn Object> {
        crate::ordinance_carpool_incentive::SC4OrdinanceCarpoolIncentive::new()
    }),
    ComClass::new(0xa2bf1e43, || -> Rc<dyn Object> { crate::ordinance_clean_air::SC4OrdinanceCleanAir::new() }),
    ComClass::new(0x00d0723d, || -> Rc<dyn Object> {
        crate::ordinance_community_cpr_training::SC4OrdinanceCommunityCPRTraining::new()
    }),
    ComClass::new(0x40d07236, || -> Rc<dyn Object> { crate::ordinance_free_clinics::OrdinanceFreeClinics::new() }),
    ComClass::new(0x815b4cef, || -> Rc<dyn Object> {
        crate::ordinance_junior_sports_league::OrdinanceJuniorSportsLeague::new()
    }),
    ComClass::new(0x22f6e80c, || -> Rc<dyn Object> {
        crate::ordinance_landfill_gas_recovery::OrdinanceLandfillGasRecovery::new()
    }),
    ComClass::new(0xa0d07129, || -> Rc<dyn Object> {
        crate::ordinance_legalize_gambling::OrdinanceLegalizeGambling::new()
    }),
    ComClass::new(0x62bf1daa, || -> Rc<dyn Object> {
        crate::ordinance_mandatory_smoke_detectors::SC4OrdinanceMandatorySmokeDetectors::new()
    }),
    ComClass::new(0x62bf1db9, || -> Rc<dyn Object> {
        crate::ordinance_neighborhoodwatch::OrdinanceNeighborhoodWatch::new()
    }),
    ComClass::new(0xe0d0722e, || -> Rc<dyn Object> {
        crate::ordinance_nuclear_free_zone::SC4OrdinanceNuclearFreeZone::new()
    }),
    ComClass::new(0x22f6e81b, || -> Rc<dyn Object> {
        crate::ordinance_paper_reduction_act::SC4OrdinancePaperReductionAct::new()
    }),
    ComClass::new(0x82b9999b, || -> Rc<dyn Object> {
        crate::ordinance_power_conservation::SC4OrdinancePowerConservation::new()
    }),
    ComClass::new(0xe0d07233, || -> Rc<dyn Object> {
        crate::ordinance_pro_reading_campaign::OrdinanceProReadingCampaign::new()
    }),
    ComClass::new(0xa2bf1de5, || -> Rc<dyn Object> {
        crate::ordinance_shuttle_service::SC4OrdinanceShuttleService::new()
    }),
    ComClass::new(0xc2f6e81f, || -> Rc<dyn Object> {
        crate::ordinance_tire_recycling::SC4OrdinanceTireRecycling::new()
    }),
    ComClass::new(0x62f6e7cf, || -> Rc<dyn Object> {
        crate::ordinance_tourist_promotion::OrdinanceTouristPromotion::new()
    }),
    ComClass::new(0x42bf1e18, || -> Rc<dyn Object> { crate::ordinance_trash_presort::OrdinanceTrashPresort::new() }),
    ComClass::new(0xc2bf1e04, || -> Rc<dyn Object> {
        crate::ordinance_vehicle_emission_standard::SC4OrdinanceVehicleEmissionStandard::new()
    }),
    ComClass::new(0x02bf1dfa, || -> Rc<dyn Object> {
        crate::ordinance_water_conservation::SC4OrdinanceWaterConservation::new()
    }),
    ComClass::new(0xc2bf1dc5, || -> Rc<dyn Object> { crate::ordinance_youth_curfew::SC4OrdinanceYouthCurfew::new() }),
];
