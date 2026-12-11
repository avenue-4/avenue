//! The services table: the only list of the game's SL service pointers, held as the slots of the game context ([`av_core::Context`]).
//! One row per SL global, in three scopes, in the order they are stored: 22 app, 53 city, 6 view. Then come the static-class slots, which have no SL global and hold the static functions of an avenue class.
//! Each row names the SL global, its type, and the functions that write it ([`av_core::SlFn`]).
//! For each slot the context has `x()` (panics when null), `try_x()` (only where the code tests the pointer) and `set_x(v)`.
//! The writers are [`sl_accessor`] (city and view scopes) and `avenue::sl` (app scope, which needs the app's concrete services). Each runs inside `ctx().during(SlFn::.., ..)`, so the context records which function wrote each slot.
//! Not in the table yet: `SL::spTerrainView`, which is zeroed on city shutdown but not yet set by any code. Ownership is strong (`Rc`) for every slot; the weak-slot step (planned, section 2.2) will add the distinction between counted and raw references.
//! Room for the next parts: the message catalog (`msg/`, section 3) and the typed service and COM lookups (`ctx().service`, `ctx().create`) go next to this table, over the same context.
//! System services and COM: `GetFramework()` is `ctx().fw()` / `ctx().try_fw()`. `GetSystemService(sid, iid)` is `ctx().service::<dyn I>(sid)` or, for a face with no [`Interface`](framework::object::InterfaceId), `ctx().service_any::<T>(sid, iid)`. `COM()->GetClassObject(clsid, iid)` is `ctx().create::<dyn I>(clsid)` or `ctx().create_any::<T>(clsid, iid)`.
//! The services the game's classes share have typed accessors over that lookup (`system`): `ctx().try_game_data_registry()`, `ctx().try_animation_tick_manager()`, `ctx().try_ms2_service()`, and so on; callers use them instead of the numeric IDs.
//! Whoever creates a service registers the face each IID gives (`ctx().add_service_face_any`). Removing a system service also drops its ID (`link_framework`).
//! Faces the boot registers and requests, with these types:
//! - (`SID_MESSAGE_SERVER2`, `IID_IGZMESSAGESERVER2`): `dyn framework::message2::MessageServer2Interface`
//! - (`SID_MESSAGE_SERVER`, `IID_IGZMESSAGESERVER`): `av_win::rz::MessageServer`
//! - (`SID_RESOURCE_MANAGER`, `IID_IGZPERSISTRESOURCEMANAGER`): `dyn crate::iface::PersistResourceManagerInterface`
//! - (`SID_COMMAND_SERVER`, `IID_IGZCOMMANDSERVER`): `dyn crate::sl::CommandServerInterface` (`av_lib::gz_command::CommandServerImpl`)
//! - (`SID_UI_SCRIPT_SERVICE`, `IID_IGZUISCRIPTSERVICE`): `RefCell<script::ui::UIScriptService>`, and `dyn av_lib::utility::UIScriptService` for the typed callers
//! - (`SID_GRAPHIC_SYSTEM`, `IID_IGZGRAPHICSYSTEM`): `dyn av_win::draw::GraphicSystemInterface`
//! - (`LANGUAGE_SERVICE_ID`, `LANGUAGE_MANAGER_IID`) of `framework::language`: `RefCell<framework::language::LanguageManager>`
//! - (`game_data_registry::SERVICE_ID`, `ids::IID_ISC4GAMEDATAREGISTRY`): `dyn crate::GameDataRegistryInterface`

use crate::*;

pub mod sl_accessor;
mod system;

pub use av_core::{Scope, SlFn, SlotInfo, SlotSet};

av_core::services! {
    /// The SL globals, by scope.
    pub struct Services;
    App {
        sc4, try_sc4, set_app: dyn ApplicationInterface = "spSC4", set [AppCreate];
        /// Cheat code manager pointer, stored at the first app-init step from the app's `GetCheatCodeManager`.
        ccm, try_ccm, set_ccm: dyn crate::sl::CheatCodeManagerInterface = "spCCM", set [AppInit1];
        /// SL::spCommandServer (CommandServerInterface)
        command_server, try_command_server, set_command_server: dyn crate::sl::CommandServerInterface = "spCommandServer", set [AppInit1];
        render_properties, try_render_properties, set_render_properties: dyn RenderPropertiesInterface = "spRenderProperties", set [AppInit1];
        /// Image factory pointer, stored at the first app-init step from the app's `GetImageFactory`.
        gf, try_gf, set_gf: dyn crate::gz::GimexFactoryInterface = "spGF", set [AppInit1];
        /// Preferences pointer, stored at the first app-init step from the app's `GetPreferences`.
        preferences, try_preferences, set_preferences: crate::app::Preferences = "spPreferences", set [AppInit1];
        string_detokenizer, try_string_detokenizer, set_string_detokenizer: dyn StringDetokenizerInterface = "spStringDetokenizer", set [AppInit1];
        win_location_saver, try_win_location_saver, set_win_location_saver: dyn ISLWinLocationSaver = "spWinLocationSaver", set [AppInit1];
        glyph_texture_manager, try_glyph_texture_manager, set_glyph_texture_manager: dyn GlyphTextureManagerInterface = "spGlyphTextureManager", set [AppInit1];
        lua, try_lua, set_lua: dyn LuaInterface = "spLua", set [AppInit1];
        /// SL::spGS (GraphicSystemInterface, IID 0x7546940)
        gs, try_gs, set_gs: dyn crate::sl::GraphicSystemInterface = "spGS", set [AppInit1];
        gs2, try_gs2, set_gs2: dyn GraphicSystem2Interface = "spGS2", set [AppInit1];
        g_driver, try_g_driver, set_g_driver: dyn GDriverInterface = "spGDriver", set [AppInit1];
        /// SL::spRM (PersistResourceManagerInterface, IID 0x656b8efc, service 0x056b906e): the port's
        /// `persist::PersistResourceManagerImpl` in the game; any `persist::iface::PersistResourceManagerInterface`.
        rm, try_rm, set_rm: dyn persist::iface::PersistResourceManagerInterface = "spRM", set [AppInit1];
        feature_manager, try_feature_manager, set_feature_manager: dyn FeatureManagerInterface = "spFeatureManager", set [AppInit1];
        /// SL::spRDD (RealtimeDebugDisplay, service 0x8414a2c2)
        rdd, try_rdd, set_rdd: dyn crate::sl::RealtimeDebugDisplay = "spRDD", set [AppInit1];
        /// SL::spSS (SndSysInterface)
        ss, try_ss, set_ss: dyn crate::sl::SndSysInterface = "spSS", set [AppInit1];
        /// Unlike the original game, the port has one message server, `av_win::rz::MessageServer`,
        /// and no reader needs another; the slot holds it typed.
        ms, try_ms, set_ms: av_win::rz::MessageServer = "spMS", set [AppInit1];
        /// SL::spMS2 (MessageServer2Interface, IID 0x652294c7)
        ms2, try_ms2, set_ms2: dyn framework::message2::MessageServer2Interface = "spMS2", set [AppInit1];
        texture_binding_factory, try_texture_binding_factory, set_texture_binding_factory: dyn TextureBindingFactoryInterface = "spTextureBindingFactory", set [AppInit1];
        /// Main app window, set alongside the app window's `WinInterface` face at the second app-init step.
        win_app, try_win_sc4_app, set_win_sc4_app: dyn crate::WinAppInterface = "spWinSC4App", set [AppInit2];
        /// The same object as the main app window, viewed as its `WinInterface` face. It is the parent of the app's modal dialogs. Stored at the second app-init step.
        win_app_win, try_win_sc4_app_win, set_win_sc4_app_win: dyn WinInterface = "spWinSC4AppWin", set [AppInit2];
    }
    City {
        city, try_city, set_city: dyn CityInterface = "spCity", set [CityCreate], reset [CityDestroy];
        terrain, try_terrain, set_terrain: dyn TerrainInterface = "spTerrain", set [CityInit], reset [CityShutdown];
        terrain_map, try_terrain_map, set_terrain_map: dyn TerrainMapInterface = "spTerrainMap", set [CityInit], reset [CityShutdown];
        surface_water, try_surface_water, set_surface_water: dyn SurfaceWaterInterface = "spSurfaceWater", set [CityInit], reset [CityShutdown];
        demolition, try_demolition, set_demolition: dyn DemolitionInterface = "spDemolition", set [CityInit], reset [CityShutdown];
        dispatch_manager, try_dispatch_manager, set_dispatch_manager: dyn DispatchManagerInterface = "spDispatchManager", set [CityInit], reset [CityShutdown];
        lot_manager, try_lot_manager, set_lot_manager: dyn LotManager = "spLotManager", set [CityInit], reset [CityShutdown];
        occupant_manager, try_occupant_manager, set_occupant_manager: dyn OccupantManagerInterface = "spOccupantManager", set [CityInit], reset [CityShutdown];
        prop_manager, try_prop_manager, set_prop_manager: dyn PropManagerInterface = "spPropManager", set [CityInit], reset [CityShutdown];
        zone_manager, try_zone_manager, set_zone_manager: dyn ZoneManagerInterface = "spZoneManager", set [CityInit], reset [CityShutdown];
        lot_configuration_manager, try_lot_configuration_manager, set_lot_configuration_manager: dyn LotConfigurationManagerInterface = "spLotConfigurationManager", set [CityInit], reset [CityShutdown];
        effects_manager, try_effects_manager, set_effects_manager: dyn EffectsManagerInterface = "spEffectsManager", set [CityInit], reset [CityShutdown];
        lot_developer, try_lot_developer, set_lot_developer: dyn LotDeveloperInterface = "spLotDeveloper", set [CityInit], reset [CityShutdown];
        tract_developer, try_tract_developer, set_tract_developer: dyn TractDeveloperInterface = "spTractDeveloper", set [CityInit], reset [CityShutdown];
        landfill_developer, try_landfill_developer, set_landfill_developer: dyn LandfillDeveloperInterface = "spLandfillDeveloper", set [CityInit], reset [CityShutdown];
        airport_developer, try_airport_developer, set_airport_developer: dyn AirportDeveloperInterface = "spAirportDeveloper", set [CityInit], reset [CityShutdown];
        seaport_developer, try_seaport_developer, set_seaport_developer: dyn SeaportDeveloperInterface = "spSeaportDeveloper", set [CityInit], reset [CityShutdown];
        advisor_system, try_advisor_system, set_advisor_system: dyn AdvisorSystemInterface = "spAdvisorSystem", set [CityInit], reset [CityShutdown];
        tutorial_system, try_tutorial_system, set_tutorial_system: dyn TutorialSystemInterface = "spTutorialSystem", set [CityInit], reset [CityShutdown];
        disaster_layer, try_disaster_layer, set_disaster_layer: dyn DisasterLayerInterface = "spDisasterLayer", set [CityInit], reset [CityShutdown];
        park_manager, try_park_manager, set_park_manager: dyn ParkManagerInterface = "spParkManager", set [CityInit], reset [CityShutdown];
        vehicle_manager, try_vehicle_manager, set_vehicle_manager: dyn AutomataManagerInterface = "spVehicleManager", set [CityInit], reset [CityShutdown];
        pedestrian_manager, try_pedestrian_manager, set_pedestrian_manager: dyn AutomataManagerInterface = "spPedestrianManager", set [CityInit], reset [CityShutdown];
        aircraft_manager, try_aircraft_manager, set_aircraft_manager: dyn AutomataManagerInterface = "spAircraftManager", set [CityInit], reset [CityShutdown];
        watercraft_manager, try_watercraft_manager, set_watercraft_manager: dyn AutomataManagerInterface = "spWatercraftManager", set [CityInit], reset [CityShutdown];
        traffic_network_map, try_traffic_network_map, set_traffic_network_map: dyn TrafficNetworkMapInterface = "spTrafficNetworkMap", set [CityInit], reset [CityShutdown];
        network_lot_manager, try_network_lot_manager, set_network_lot_manager: dyn NetworkLotManagerInterface = "spNetworkLotManager", set [CityInit], reset [CityShutdown];
        simulator, try_simulator, set_simulator: dyn SimulatorInterface = "spSimulator", set [CityInit], reset [CityShutdown];
        aura_sim, try_aura_sim, set_aura_sim: dyn AuraSimulatorInterface = "spAuraSim", set [CityInit], reset [CityShutdown];
        budget_sim, try_budget_sim, set_budget_sim: dyn BudgetSimulatorInterface = "spBudgetSim", set [CityInit], reset [CityShutdown];
        building_development_sim, try_building_development_sim, set_building_development_sim: dyn BuildingDevelopmentSimulatorInterface = "spBuildingDevelopmentSim", set [CityInit], reset [CityShutdown];
        commercial_sim, try_commercial_sim, set_commercial_sim: dyn CommercialSimulatorInterface = "spCommercialSim", set [CityInit], reset [CityShutdown];
        crime_sim, try_crime_sim, set_crime_sim: dyn CrimeSimulatorInterface = "spCrimeSim", set [CityInit], reset [CityShutdown];
        demand_sim, try_demand_sim, set_demand_sim: dyn DemandSimulatorInterface = "spDemandSim", set [CityInit], reset [CityShutdown];
        fire_protection_sim, try_fire_protection_sim, set_fire_protection_sim: dyn FireProtectionSimulatorInterface = "spFireProtectionSim", set [CityInit], reset [CityShutdown];
        flammability_sim, try_flammability_sim, set_flammability_sim: dyn FlammabilitySimulatorInterface = "spFlammabilitySim", set [CityInit], reset [CityShutdown];
        flora_sim, try_flora_sim, set_flora_sim: dyn FloraSimulatorInterface = "spFloraSim", set [CityInit], reset [CityShutdown];
        industrial_sim, try_industrial_sim, set_industrial_sim: dyn IndustrialSimulatorInterface = "spIndustrialSim", set [CityInit], reset [CityShutdown];
        land_value_sim, try_land_value_sim, set_land_value_sim: dyn LandValueSimulatorInterface = "spLandValueSim", set [CityInit], reset [CityShutdown];
        neighbors_sim, try_neighbors_sim, set_neighbors_sim: dyn NeighborsSimulatorInterface = "spNeighborsSim", set [CityInit], reset [CityShutdown];
        ordinance_sim, try_ordinance_sim, set_ordinance_sim: dyn OrdinanceSimulatorInterface = "spOrdinanceSim", set [CityInit], reset [CityShutdown];
        plumbing_sim, try_plumbing_sim, set_plumbing_sim: dyn PlumbingSimulatorInterface = "spPlumbingSim", set [CityInit], reset [CityShutdown];
        police_sim, try_police_sim, set_police_sim: dyn PoliceSimulatorInterface = "spPoliceSim", set [CityInit], reset [CityShutdown];
        pollution_sim, try_pollution_sim, set_pollution_sim: dyn PollutionSimulatorInterface = "spPollutionSim", set [CityInit], reset [CityShutdown];
        power_sim, try_power_sim, set_power_sim: dyn PowerSimulatorInterface = "spPowerSim", set [CityInit], reset [CityShutdown];
        residential_sim, try_residential_sim, set_residential_sim: dyn ResidentialSimulatorInterface = "spResidentialSim", set [CityInit], reset [CityShutdown];
        traffic_sim, try_traffic_sim, set_traffic_sim: dyn TrafficSimulatorInterface = "spTrafficSim", set [CityInit], reset [CityShutdown];
        weather_sim, try_weather_sim, set_weather_sim: dyn WeatherSimulatorInterface = "spWeatherSim", set [CityInit], reset [CityShutdown];
        zone_developer, try_zone_developer, set_zone_developer: dyn ZoneDeveloperInterface = "spZoneDeveloper", set [CityInit], reset [CityShutdown];
        civic_building_sim, try_civic_building_sim, set_civic_building_sim: dyn CivicBuildingSimulatorInterface = "spCivicBuildingSim", set [CityInit], reset [CityShutdown];
        prop_developer, try_prop_developer, set_prop_developer: dyn PropDeveloperInterface = "spPropDeveloper", set [CityInit], reset [CityShutdown];
        /// 24-hour clock, stored at city init from the city's `Get24HourClock`.
        clock_24_hour, try_clock_24_hour, set_clock_24_hour: dyn TwentyFourHourClockInterface = "sp24HourClock", set [CityInit], reset [CityShutdown];
        history_warehouse, try_history_warehouse, set_history_warehouse: dyn HistoryWarehouseInterface = "spHistoryWarehouse", set [CityInit], reset [CityShutdown];
    }
    View {
        /// The 3D view window, stored when the 3D view is created.
        view3d, try_view3d, set_view3d: dyn View3DWinInterface = "spView3D", set [View3DCreate, View3DInit], reset [View3DShutdown];
        /// The `WinInterface` face of the 3D view, taken from the 3D view window at 3D view init.
        view3d_win, try_view3d_win, set_view3d_win: dyn WinInterface = "spView3DWin", set [View3DInit], reset [View3DShutdown];
        /// Set when the 3D view initialises, by asking the view for its model maker.
        model_maker, try_model_maker, set_model_maker: dyn ModelMakerInterface = "spModelMaker", set [View3DInit], reset [View3DShutdown];
        /// SL::spRenderer (SL::OnView3DInit: spView3D->GetRenderer, the Render3D of the avenue).
        renderer, try_renderer, set_renderer: dyn Render3DInterface = "spRenderer", set [View3DInit], reset [View3DShutdown];
        /// The view utilities object, obtained from the renderer at 3D view init.
        view_utilities, try_view_utilities, set_view_utilities: dyn ViewUtilitiesInterface = "spViewUtilities", set [View3DInit], reset [View3DShutdown];
        /// Lighting manager, stored at 3D view init.
        lighting_manager, try_lighting_manager, set_lighting_manager: dyn LightingManagerInterface = "spLightingManager", set [View3DInit], reset [View3DShutdown];
    }
    Static {
        /// Static functions of the view-utilities class; the avenue stores its implementer at boot.
        view_utility_statics, try_view_utility_statics, set_view_utility_statics: dyn crate::app::ViewUtilityStatics = "SC4ViewUtilities", set [];
        /// The query-dialog entry point for view input control; the avenue stores its implementer at boot.
        view_input_control_query_statics, try_view_input_control_query_statics, set_view_input_control_query_statics: dyn crate::app::ViewInputControlQueryStatics = "cSC4ViewInputControlQuery", set [];
        /// Constructor for the place-lot view input control, taking `int, unsigned, unsigned, bool`; the avenue stores it at boot.
        view_input_control_place_lot_statics, try_view_input_control_place_lot_statics, set_view_input_control_place_lot_statics: dyn crate::app::ViewInputControlPlaceLotStatics = "cSC4ViewInputControlPlaceLot", set [];
        /// Constructor for the advisor UI image window proc, taking an `int`; the avenue stores the Advisors implementer at boot.
        advisor_ui_image_win_proc_statics, try_advisor_ui_image_win_proc_statics, set_advisor_ui_image_win_proc_statics: dyn crate::advisors_api::AdvisorUIImageWinProcStaticsInterface = "cSC4AdvisorUIImageWinProc", set [];
        /// Building occupant: the zone-to-density conversion and the occupant constructor; the avenue stores its implementer at boot.
        building_occupant_statics, try_building_occupant_statics, set_building_occupant_statics: dyn crate::app::BuildingOccupantStaticsInterface = "cSC4BuildingOccupant", set [];
        /// Constructors for the volcano lava and marked-cell-view objects; the avenue stores them at boot.
        marked_cell_view_statics, try_marked_cell_view_statics, set_marked_cell_view_statics: dyn crate::app::MarkedCellViewStatics = "SC4MarkedCellView", set [];
        /// The Lua scripting interface looked up from the top of a Lua state; the av_lua crate's `SCLua::of_state` is stored at boot.
        sclua_of_state_statics, try_sclua_of_state_statics, set_sclua_of_state_statics: dyn crate::sclua::LuaOfStateStatics = "cSCLua", set [];
        /// Loads localized strings for the current language; the avenue stores its implementer at boot.
        sl_string_env, try_sl_string_env, set_sl_string_env: dyn crate::lib_api::SLStringEnv = "cSLString", set [];
        /// The resource manager's `GetResource`, `GetPrivateResource` and `TestForKey`, which the buffer readers call; the avenue stores its implementer at boot.
        rm_buffer, try_sp_rm_buffer, set_sp_rm_buffer: dyn crate::lib_api::SLBufferResourceManager = "cSLBuffer", set [];
        /// The app's `sl` functions (cSLString, cSLBuffer, the SL globals of concrete app types)
        /// for the crates carved out of avenue (step 3a; the avenue stores its implementer at boot).
        app_statics, try_app_statics, set_app_statics: dyn crate::app::AppStaticsInterface = "SC4App", set [];
        /// Font calls used to build the call-number texture for pylon occupants; the avenue stores the dispatch view's implementer at boot.
        pylon_call_number_graphics, try_pylon_call_number_graphics, set_pylon_call_number_graphics: dyn crate::lib_api::PylonCallNumberGraphics = "cSC4PylonOccupant", set [];
    }
}

/// The services table (one row per slot, in declaration order): what tools, tests and the panic
/// messages read.
pub const SERVICES: &[SlotInfo] = <Services as av_core::ServiceTable>::TABLE;

#[cfg(test)]
mod tests;
