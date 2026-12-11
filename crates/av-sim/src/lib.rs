//! `Sim`: port of the original game module (sc4plan --prepare).
#[macro_use]
mod plain_state;
pub mod airport_developer;
pub mod aura_simulator;
pub mod budget_simulator;
pub mod building_development_simulator;
pub mod civic_building_simulator;
pub mod commercial_simulator;
pub mod crime_simulator;
pub mod demand_simulator;
pub mod department_budget;
pub mod extension;
pub mod fire_plane_dispatch_source;
pub mod fire_protection_simulator;
pub mod flammability_simulator;
pub mod flora_occupant;
pub mod flora_simulator;
pub mod growth_developer;
pub mod industrial_simulator;
pub mod land_value_simulator;
pub mod landfill_developer;
pub mod landfill_occupant;
pub mod landfill_zone;
pub mod lot;
pub mod lot_configuration_filter;
pub mod lot_developer;
pub mod neighbors_simulator;
pub mod ordinance_carpool_incentive;
pub mod ordinance_clean_air;
pub mod ordinance_community_cpr_training;
pub mod ordinance_free_clinics;
pub mod ordinance_junior_sports_league;
pub mod ordinance_landfill_gas_recovery;
pub mod ordinance_legalize_gambling;
pub mod ordinance_mandatory_smoke_detectors;
pub mod ordinance_neighborhoodwatch;
pub mod ordinance_nuclear_free_zone;
pub mod ordinance_paper_reduction_act;
pub mod ordinance_power_conservation;
pub mod ordinance_pro_reading_campaign;
pub mod ordinance_shuttle_service;
pub mod ordinance_simple;
pub mod ordinance_simulator;
pub mod ordinance_tire_recycling;
pub mod ordinance_tourist_promotion;
pub mod ordinance_trash_presort;
pub mod ordinance_vehicle_emission_standard;
pub mod ordinance_water_conservation;
pub mod ordinance_youth_curfew;
pub mod park_manager;
pub mod path_finder;
pub mod plumbing_simulator;
pub mod police_helicopter_dispatch_source;
pub mod police_simulator;
pub mod pollution_simulator;
pub mod port_developer;
pub mod power_simulator;
pub mod prop_developer;
pub mod protection_simulator;
pub mod residential_simulator;
pub mod safe_list;
pub mod seaport_developer;
pub mod sim_trace;
#[cfg(test)]
mod test_alloc;
pub mod tract_developer;
pub mod traffic_simulator;
pub mod water_pathfinder;
pub mod weather_simulator;
pub mod zone_developer;

/// The classes this crate registers with COM, for the test facade (docs/CONTRACT-TESTS.md).
pub mod classes;
mod thread_state;
pub use classes::CLASSES;

#[cfg(test)]
mod extension_parity_tests;
#[cfg(test)]
mod tests_limit_timer_clock;
#[cfg(test)]
mod tests_original_save;
#[cfg(test)]
mod tests_state_wave14a;
