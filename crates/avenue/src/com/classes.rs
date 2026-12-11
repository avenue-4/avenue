//! The classes of the COMDirector table (`crate::com_director`) that have a Rust port: the
//! `COM_Create<Class>` of each (`return new <Class>;`) as the port's constructor in a
//! [`ComRc`](super::ComRc). The CLSIDs are the table's (read from the `COM_c<Class>CLSID`
//! functions); `tests/com_classes.rs` checks each object against the IIDs the original's
//! interface answers (`tools/sc4skel.py`, from the binary).

use framework::class_registry::ClassObjectFactory;

use crate::com_factory;

/// The two system services in the table: a [`ComService`](super::ComService) that answers the interface IDs for the message server and the Lua script server, with queries also resolved through the system-service and base unknown interfaces.
macro_rules! service_factory {
    ($name:literal, [$($iid:literal),*], $make:path) => {{
        fn factory() -> Box<dyn ::framework::Object> {
            Box::new(crate::com::ComRc(std::rc::Rc::new(super::ComService::new($name, &[$($iid),*], $make))))
        }
        factory as ClassObjectFactory
    }};
}

/// The factory of a ported class of the table, `None` for the others (they stay
/// `not_ported_factory!`).
pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        0x252294e9 => service_factory!(
            "cGZMessageServer2",
            [0x652294c7, 0x287fb697, 0x00000001],
            crate::app::services::new_message_server2
        ),
        0xcbd101a9 => service_factory!(
            "cGZLuaScriptServer",
            [0x00000001, 0x4bd10129, 0x287fb697],
            crate::app::services::new_lua_script_server
        ),
        // Render3D
        // (kept by `mod_world` as well: the mod shaders' frame block reads its port-only matrices)
        0xe9c622d8 => com_factory!(crate::mod_world::track_renderer(crate::render_3d::Render3D::new())),
        // CameraControlImpl
        0xc9c628ec => com_factory!(crate::camera_control::CameraControlImpl::new()),
        // AnimationTickManager
        0xa9c73857 => com_factory!(crate::animation_tick_manager::AnimationTickManager::new()),
        // SurfaceWater
        0x0b8da7db => com_factory!(::av_terrain::surface_water::SurfaceWater::new()),
        // TwentyFourHourClock
        0xa7e7f929 => com_factory!(crate::twenty_four_hour_clock::TwentyFourHourClock::new()),
        // City
        0x8990c372 => com_factory!(crate::city2::City::new()),
        // RegionalCity
        0x6a037c24 => com_factory!(crate::region::regional_city::RegionalCity::new()),
        // Demolition
        0x0990c38a => com_factory!(crate::demolition::Demolition::new()),
        // NetworkManager (0xc990bd46): not bound, its ctor reaches av_lib's
        // `utility.rs:605` todo (SL::spRM has no PersistResourceManagerInterface trait).
        // DispatchManager
        0x4990bd93 => com_factory!(crate::dispatch_manager::DispatchManager::new()),
        // PropManager
        0xa990bd10 => com_factory!(crate::prop_manager::PropManager::new()),
        // ZoneManager
        0x298f9b2d => com_factory!(crate::zone_manager::ZoneManager::new()),
        // LotConfigurationManager
        0x299062c0 => com_factory!(crate::lot_configuration_manager::LotConfigurationManager::new()),
        // PropDeveloper
        0x89c48f47 => com_factory!(::av_sim::prop_developer::PropDeveloper::new()),
        // WealthRequester
        0x89c49986 => com_factory!(::av_sim::prop_developer::WealthRequester::new()),
        // NetworkLotManager
        0xe9a6cd3b => com_factory!(::av_networks::network_lot::NetworkLotManager::new()),
        // GrowthDeveloper
        0x0990c138 => com_factory!(::av_sim::growth_developer::GrowthDeveloper::new()),
        // BusinessUnit
        0x4a232da8 => com_factory!(::av_sim::lot::BusinessUnit::new()),
        // ZoneDeveloper
        0x498f9b01 => com_factory!(::av_sim::zone_developer::ZoneDeveloper::new()),
        // LotDeveloper
        0xa990bfe0 => com_factory!(::av_sim::lot_developer::LotDeveloper::new()),
        // TractDeveloper
        0x2990c142 => com_factory!(::av_sim::tract_developer::TractDeveloper::new()),
        // HistoryWarehouse
        0x89efa536 => com_factory!(crate::history_warehouse::HistoryWarehouse::new()),
        // TrafficNetworkMap
        0x6a0f82b2 => com_factory!(crate::traffic_network_map::TrafficNetworkMap::new()),
        // LandfillDeveloper
        0xea09d4ae => com_factory!(::av_sim::landfill_developer::LandfillDeveloper::new()),
        // AirportDeveloper
        0xaa2049a1 => com_factory!(::av_sim::airport_developer::AirportDeveloper::new()),
        // SeaportDeveloper
        0xea230a28 => com_factory!(::av_sim::seaport_developer::SeaportDeveloper::new()),
        // ParkManager
        0xaa3fe6bc => com_factory!(::av_sim::park_manager::ParkManager::new()),
        // EffectsParser
        0xa956ad14 => com_factory!(::av_effects::effects_parser::EffectsParser::new()),
        // EffectsManager
        0x49822f75 => com_factory!(::av_effects::effects_manager::EffectsManager::new()),
        // EffectsResource
        0x2a5118ad => com_factory!(::av_effects::effects_resource::EffectsResource::new()),
        // ConfigRuleManager
        0x0a1d8285 => com_factory!(crate::config_rule_manager::ConfigRuleManager::new()),
        // OccupantManager
        0x098f964d => com_factory!(crate::occupant_manager::OccupantManager::new()),
        // BuildingOccupant
        0xa9bd882d => com_factory!(crate::building_occupant::BuildingOccupant::new()),
        // FireOccupant
        0x29d25f1d => com_factory!(::av_disasters::fire_occupant::FireOccupant::new()),
        // PowerLineOccupant
        0xc9c05c5d => com_factory!(::av_networks::power_line_occupant::PowerLineOccupant::new()),
        // PowerPoleOccupant
        0x09c05c6a => com_factory!(::av_networks::power_line_occupant::PowerPoleOccupant::new()),
        // FloraOccupant
        0xa9c05c85 => com_factory!(::av_sim::flora_occupant::FloraOccupant::new()),
        // ConstructionOccupant
        0xa97f909e => com_factory!(::av_lib::construction_occupant::ConstructionOccupant::new()),
        // FoundationOccupant
        0x49c05c8f => com_factory!(::av_lib::foundation_occupant::FoundationOccupant::new()),
        // LotBaseTextureOccupant
        0xc97f987c => com_factory!(::av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new()),
        // LotRetainingWallOccupant
        0x49c05c9f => com_factory!(::av_lib::lot_retaining_wall_occupant::LotRetainingWallOccupant::new()),
        // ComplexViewOccupantFilter
        0xca0e3852 => com_factory!(::av_ui::win_map_view::ComplexViewOccupantFilter::new()),
        // NetworkLayoutCustomView
        0x4b8ea424 => com_factory!(::av_networks::network_layout_view::NetworkLayoutCustomView::new()),
        // Simulator
        0x2990c1e5 => com_factory!(::av_ui::simulator::Simulator::new()),
        // WeatherSimulator
        0x2990c1bc => com_factory!(::av_sim::weather_simulator::WeatherSimulator::new()),
        // FloraSimulator
        0xc990c034 => com_factory!(::av_sim::flora_simulator::FloraSimulator::new()),
        // AuraSimulator
        0x0990bdd8 => com_factory!(::av_sim::aura_simulator::AuraSimulator::new()),
        // BuildingDevelopmentSimulator
        0x8990be7a => com_factory!(::av_sim::building_development_simulator::BuildingDevelopmentSimulator::new()),
        // CrimeSimulator
        0x8990c09a => com_factory!(::av_sim::crime_simulator::CrimeSimulator::new()),
        // DemandSimulator
        0x2990bff2 => com_factory!(::av_sim::demand_simulator::DemandSimulator::new()),
        // DepartmentBudget
        0xe990bffc => com_factory!(::av_sim::department_budget::DepartmentBudget::new()),
        // FireProtectionSimulator
        0x2990c05a => com_factory!(::av_sim::fire_protection_simulator::FireProtectionSimulator::new()),
        // FlammabilitySimulator
        0xe990c045 => com_factory!(::av_sim::flammability_simulator::FlammabilitySimulator::new()),
        // IndustrialSimulator
        0xa990c022 => com_factory!(::av_sim::industrial_simulator::IndustrialSimulator::new()),
        // LandValueSimulator
        0xe990c18e => com_factory!(::av_sim::land_value_simulator::LandValueSimulator::new()),
        // NeighborsSimulator
        0xc990c0a4 => com_factory!(::av_sim::neighbors_simulator::NeighborsSimulator::new()),
        // NeighborConnection
        0x0a134f24 => com_factory!(::av_sim::neighbors_simulator::NeighborConnection::new()),
        // NeighborDeal
        0x2a134f42 => com_factory!(::av_sim::neighbors_simulator::NeighborDeal::new()),
        // OrdinanceSimulator
        0xa990c08e => com_factory!(::av_sim::ordinance_simulator::OrdinanceSimulator::new()),
        // PlumbingSimulator
        0x0990c075 => com_factory!(::av_sim::plumbing_simulator::PlumbingSimulator::new()),
        // PoliceSimulator
        0x6990c04f => com_factory!(::av_sim::police_simulator::PoliceSimulator::new()),
        // PollutionSimulator
        0x8990c065 => com_factory!(::av_sim::pollution_simulator::PollutionSimulator::new()),
        // PowerSimulator
        0x0990c005 => com_factory!(::av_sim::power_simulator::PowerSimulator::new()),
        // ResidentialSimulator
        0x4990c013 => com_factory!(::av_sim::residential_simulator::ResidentialSimulator::new()),
        // TrafficSimulator
        0x6990c1aa => com_factory!(::av_sim::traffic_simulator::TrafficSimulator::new()),
        // CivicBuildingSimulator
        0x0a413481 => com_factory!(::av_sim::civic_building_simulator::CivicBuildingSimulator::new()),
        // MySimAgentSimulator
        0x29e37dec => com_factory!(::av_advisors::my_sim_agent_simulator::MySimAgentSimulator::new()),
        // PoliceHelicopterDispatchSource
        0x0c0b06e8 => {
            com_factory!(::av_sim::police_helicopter_dispatch_source::PoliceHelicopterDispatchSource::new())
        }
        // FirePlaneDispatchSource
        0x4c0ae114 => com_factory!(::av_sim::fire_plane_dispatch_source::FirePlaneDispatchSource::new()),
        // DisasterLayer
        0x61f6abf5 => com_factory!(::av_disasters::disaster_layer::DisasterLayer::new()),
        // DisasterManagerFire
        0x69c1718e => com_factory!(::av_disasters::disaster_manager_fire::DisasterManagerFire::new()),
        // DisasterInstanceFire
        0x69c1718f => com_factory!(::av_disasters::disaster_manager_fire::DisasterInstanceFire::new()),
        // DisasterManagerEarthquake
        0x0a086bd3 => com_factory!(::av_disasters::disaster_earthquake::DisasterManagerEarthquake::new()),
        // DisasterInstanceEarthquake
        0xaa086d86 => com_factory!(::av_disasters::disaster_earthquake::DisasterInstanceEarthquake::new()),
        // DisasterManagerPipeBurst
        0x4a132fdf => com_factory!(::av_disasters::disaster_pipe_burst::DisasterManagerPipeBurst::new()),
        // DisasterInstancePipeBurst
        0x0a133012 => com_factory!(::av_disasters::disaster_pipe_burst::DisasterInstancePipeBurst::new()),
        // DisasterManagerVolcano
        0xa9b5ab9f => com_factory!(::av_disasters::disaster_volcano::DisasterManagerVolcano::new()),
        // DisasterInstanceVolcano
        0x29b5ab89 => com_factory!(::av_disasters::disaster_volcano::DisasterInstanceVolcano::new()),
        // DisasterManagerRiot
        0x4a38206c => com_factory!(::av_disasters::disaster_riot::DisasterManagerRiot::new()),
        // DisasterInstanceRiot
        0x4a38206d => com_factory!(::av_disasters::disaster_riot::DisasterInstanceRiot::new()),
        // DisasterManagerEffect
        0x6a7b3e9b => com_factory!(::av_disasters::disaster_effect::DisasterManagerEffect::new()),
        // DisasterManagerToxic
        0xebfb0402 => com_factory!(::av_disasters::disaster_toxic::DisasterManagerToxic::new()),
        // Advice
        0x8a09f5f4 => com_factory!(::av_advisors::advice::Advice::new()),
        // AdvisorSystem
        0x4a0dd616 => com_factory!(::av_advisors::advisor_system::AdvisorSystem::new()),
        // AdviceSubject
        0x6a26d049 => com_factory!(::av_advisors::advice_subject::AdviceSubject::new()),
        // RewardAdvice
        0xaa371c32 => com_factory!(::av_advisors::reward_advice::RewardAdvice::new()),
        // MySimAdvice
        0x6a9335de => com_factory!(::av_advisors::my_sim::MySimAdvice::new()),
        // AdviceNeghborDeal
        0x6a3848db => com_factory!(::av_advisors::advisor_utility::AdviceNeghborDeal::new()),
        // MySimBalloonAdvice
        0x6b70efad => com_factory!(::av_advisors::my_sim_balloon_advice::MySimBalloonAdvice::new()),
        // AdvisorUtility
        0xca2c2a2f => com_factory!(::av_advisors::advisor_utility::AdvisorUtility::new()),
        // AdvisorCityPlanning
        0x2a5f877d => com_factory!(::av_advisors::advisor_city_planning::AdvisorCityPlanning::new()),
        // CitySituationAdvice
        0x8be3753b => com_factory!(::av_advisors::city_situation_advice::CitySituationAdvice::new()),
        // TutorialSystem
        0xaa3836fb => com_factory!(::av_advisors::tutorial_system::TutorialSystem::new()),
        // OrdinanceSimple
        0x8bd4fc74 => com_factory!(::av_sim::ordinance_simple::OrdinanceSimple::new()),
        _ => {
            return super::classes_sim::factory(clsid)
                .or_else(|| super::classes_lib::factory(clsid))
                .or_else(|| super::classes_app::factory(clsid))
                .or_else(|| super::classes_net::factory(clsid))
                .or_else(|| super::classes_adv::factory(clsid))
                .or_else(|| super::classes_misc::factory(clsid));
        }
    })
}
