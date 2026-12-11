//! COM factories for the classes in this group (ticket J1-F-sim), registered with the COM director.
//! Same format as `classes.rs`: `CLSID => com_factory!(<constructor>)`.
//! Each factory creates its class through the constructor named in that type's documentation. Simple ordinances are built by the inline simple-ordinance constructor plus their vtables, as with the clean-air ordinance.

use framework::class_registry::ClassObjectFactory;

use crate::com_factory;

use av_sim::*;

pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Creates a lot by allocating it through the lot allocator, then running the default lot constructor.
        0xc9bd5d4a => com_factory!(lot::LotImpl::new_default()),
        0xe990be01 => com_factory!(budget_simulator::BudgetSimulator::new()),
        0x8990c080 => com_factory!(commercial_simulator::CommercialSimulator::new_default()),
        0xaa313c9f => com_factory!(department_budget::LineItem::new()),
        0xa2bf1ddc => com_factory!(ordinance_carpool_incentive::SC4OrdinanceCarpoolIncentive::new()),
        0xa2bf1e43 => com_factory!(ordinance_clean_air::SC4OrdinanceCleanAir::new()),
        0x00d0723d => com_factory!(ordinance_community_cpr_training::SC4OrdinanceCommunityCPRTraining::new()),
        0x40d07236 => com_factory!(ordinance_free_clinics::OrdinanceFreeClinics::new()),
        0x815b4cef => com_factory!(ordinance_junior_sports_league::OrdinanceJuniorSportsLeague::new()),
        0x22f6e80c => com_factory!(ordinance_landfill_gas_recovery::OrdinanceLandfillGasRecovery::new()),
        0xa0d07129 => com_factory!(ordinance_legalize_gambling::OrdinanceLegalizeGambling::new()),
        0x62bf1daa => com_factory!(ordinance_mandatory_smoke_detectors::SC4OrdinanceMandatorySmokeDetectors::new()),
        0x62bf1db9 => com_factory!(ordinance_neighborhoodwatch::OrdinanceNeighborhoodWatch::new()),
        0xe0d0722e => com_factory!(ordinance_nuclear_free_zone::SC4OrdinanceNuclearFreeZone::new()),
        0x22f6e81b => com_factory!(ordinance_paper_reduction_act::SC4OrdinancePaperReductionAct::new()),
        0x82b9999b => com_factory!(ordinance_power_conservation::SC4OrdinancePowerConservation::new()),
        0xe0d07233 => com_factory!(ordinance_pro_reading_campaign::OrdinanceProReadingCampaign::new()),
        0xa2bf1de5 => com_factory!(ordinance_shuttle_service::SC4OrdinanceShuttleService::new()),
        0xc2f6e81f => com_factory!(ordinance_tire_recycling::SC4OrdinanceTireRecycling::new()),
        0x62f6e7cf => com_factory!(ordinance_tourist_promotion::OrdinanceTouristPromotion::new()),
        0x42bf1e18 => com_factory!(ordinance_trash_presort::OrdinanceTrashPresort::new()),
        0xc2bf1e04 => com_factory!(ordinance_vehicle_emission_standard::SC4OrdinanceVehicleEmissionStandard::new()),
        0x02bf1dfa => com_factory!(ordinance_water_conservation::SC4OrdinanceWaterConservation::new()),
        0xc2bf1dc5 => com_factory!(ordinance_youth_curfew::SC4OrdinanceYouthCurfew::new()),
        _ => return None,
    })
}
