//! The test runs with `this` in a buffer. Services are stubbed to return values by slot number.
//! Objects get a vtable in a buffer that points at the real getters: the lot configuration
//! size getter (reads the two size bytes), the network flag getter (reads the network flag),
//! the any-network-flag check (tests the network flag), and the ID getter, which serves as the
//! active edges getter.
use super::*;
use av_iface::prelude::ctx;
use framework::libcxx::{ByAddress, UnorderedMap};
use std::collections::BTreeSet;
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct Fake {
    /// `GetNetworkManager` (`tests_place_lot_building.rs`).
    pub(super) nm: RefCell<Option<Rc<dyn NetworkManagerInterface>>>,
    log: RefCell<Vec<String>>,
    size: Cell<(u32, u32)>,
    w: Cell<f32>,
    cx: Cell<i32>,
    cz: Cell<i32>,
    flag: Cell<u32>,
    edges: Cell<i32>,
    lc: RefCell<Option<Rc<Fake>>>,
    net: RefCell<Option<Rc<Fake>>>,
    occ: RefCell<Option<Rc<Fake>>>,
    ret: Cell<i32>,
    dem_fail: Cell<bool>,
    /// Object vector of the configuration (`SetConstraintFeedback`, T-App-07).
    objs: RefCell<Option<Rc<Vec<Rc<LotConfigObject>>>>>,
}
impl Object for Fake {}
impl CityInterface for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISC4City::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4City::shutdown")
    }
    fn get_city_serial_number(&self) -> i32 {
        unimplemented!("ISC4City::get_city_serial_number")
    }
    fn set_city_serial_number(&self, _serial_number: u32) {
        unimplemented!("ISC4City::set_city_serial_number")
    }
    fn get_new_occupant_serial_number(&self) -> i32 {
        unimplemented!("ISC4City::get_new_occupant_serial_number")
    }
    fn get_original_language_and_country(&self, _language_out: &mut i32, _country_out: &mut i32) -> bool {
        unimplemented!("ISC4City::get_original_language_and_country")
    }
    fn get_last_language_and_country(&self, _language_out: &mut i32, _country_out: &mut i32) -> bool {
        unimplemented!("ISC4City::get_last_language_and_country")
    }
    fn get_city_save_file_path(&self, _path_out: &mut EngineString) {
        unimplemented!("ISC4City::get_city_save_file_path")
    }
    fn set_city_save_file_path(&self, _path: &EngineString) {
        unimplemented!("ISC4City::set_city_save_file_path")
    }
    fn get_city_name(&self, _name_out: &mut EngineString) {
        unimplemented!("ISC4City::get_city_name")
    }
    fn set_city_name(&self, _name: &EngineString) {
        unimplemented!("ISC4City::set_city_name")
    }
    fn get_city_name_changed(&self) -> bool {
        unimplemented!("ISC4City::get_city_name_changed")
    }
    fn set_city_name_changed(&self, _name_changed: bool) {
        unimplemented!("ISC4City::set_city_name_changed")
    }
    fn get_mayor_name(&self, _name_out: &mut EngineString) {
        unimplemented!("ISC4City::get_mayor_name")
    }
    fn set_mayor_name(&self, _name: &EngineString) {
        unimplemented!("ISC4City::set_mayor_name")
    }
    fn get_city_description(&self, _description_out: &mut EngineString) {
        unimplemented!("ISC4City::get_city_description")
    }
    fn set_city_description(&self, _description: &EngineString) {
        unimplemented!("ISC4City::set_city_description")
    }
    fn get_birth_date(&self) -> i32 {
        unimplemented!("ISC4City::get_birth_date")
    }
    fn set_birth_date(&self, _birth_date: u32) {
        unimplemented!("ISC4City::set_birth_date")
    }
    fn get_established(&self) -> bool {
        unimplemented!("ISC4City::get_established")
    }
    fn set_established(&self, _established: bool) {
        unimplemented!("ISC4City::set_established")
    }
    fn get_difficulty_level(&self) -> i32 {
        unimplemented!("ISC4City::get_difficulty_level")
    }
    fn set_difficulty_level(&self, _level: City_DifficultyLevel) {
        unimplemented!("ISC4City::set_difficulty_level")
    }
    fn get_world_position(&self, _x_out: &mut f32, _z_out: &mut f32) {
        unimplemented!("ISC4City::get_world_position")
    }
    fn set_world_position(&self, _x: f32, _z: f32) {
        unimplemented!("ISC4City::set_world_position")
    }
    fn get_world_base_elevation(&self) -> f32 {
        unimplemented!("ISC4City::get_world_base_elevation")
    }
    fn set_world_base_elevation(&self, _base_elevation: f32) {
        unimplemented!("ISC4City::set_world_base_elevation")
    }
    fn get_world_hemisphere(&self) -> i32 {
        unimplemented!("ISC4City::get_world_hemisphere")
    }
    fn get_demolition_utility(&self) -> Option<Rc<dyn DemolitionInterface>> {
        unimplemented!("ISC4City::get_demolition_utility")
    }
    fn get_history_warehouse(&self) -> Option<Rc<dyn HistoryWarehouseInterface>> {
        unimplemented!("ISC4City::get_history_warehouse")
    }
    fn get_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        unimplemented!("ISC4City::get_lot_manager")
    }
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        unimplemented!("ISC4City::get_occupant_manager")
    }
    fn get_prop_manager(&self) -> Option<Rc<dyn PropManagerInterface>> {
        unimplemented!("ISC4City::get_prop_manager")
    }
    fn get_zone_manager(&self) -> Option<Rc<dyn ZoneManagerInterface>> {
        unimplemented!("ISC4City::get_zone_manager")
    }
    fn get_lot_configuration_manager(&self) -> Option<Rc<dyn LotConfigurationManagerInterface>> {
        unimplemented!("ISC4City::get_lot_configuration_manager")
    }
    fn get_network_manager(&self) -> Option<Rc<dyn NetworkManagerInterface>> {
        self.nm.borrow().clone()
    }
    fn get_dispatch_manager(&self) -> Option<Rc<dyn DispatchManagerInterface>> {
        unimplemented!("ISC4City::get_dispatch_manager")
    }
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        self.log.borrow_mut().push("city.GetTrafficNetwork".into());
        self.net.borrow().clone().map(|n| n as Rc<dyn TrafficNetworkMapInterface>)
    }
    fn get_prop_developer(&self) -> Option<Rc<dyn PropDeveloperInterface>> {
        unimplemented!("ISC4City::get_prop_developer")
    }
    fn get_network_lot_manager(&self) -> Option<Rc<dyn NetworkLotManagerInterface>> {
        unimplemented!("ISC4City::get_network_lot_manager")
    }
    fn get_vehicle_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("ISC4City::get_vehicle_manager")
    }
    fn get_pedestrian_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("ISC4City::get_pedestrian_manager")
    }
    fn get_aircraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("ISC4City::get_aircraft_manager")
    }
    fn get_watercraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("ISC4City::get_watercraft_manager")
    }
    fn get_automata_controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        unimplemented!("ISC4City::get_automata_controller_manager")
    }
    fn get_automata_script_system(&self) -> Option<Rc<dyn AutomataScriptSystemInterface>> {
        unimplemented!("ISC4City::get_automata_script_system")
    }
    fn get_city_situation_manager(&self) -> Option<Rc<dyn CitySituationManagerInterface>> {
        unimplemented!("ISC4City::get_city_situation_manager")
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        unimplemented!("ISC4City::get_simulator")
    }
    fn get_aura_simulator(&self) -> Option<Rc<dyn AuraSimulatorInterface>> {
        unimplemented!("ISC4City::get_aura_simulator")
    }
    fn get_budget_simulator(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
        unimplemented!("ISC4City::get_budget_simulator")
    }
    fn get_building_development_simulator(&self) -> Option<Rc<dyn BuildingDevelopmentSimulatorInterface>> {
        unimplemented!("ISC4City::get_building_development_simulator")
    }
    fn get_commercial_simulator(&self) -> Option<Rc<dyn CommercialSimulatorInterface>> {
        unimplemented!("ISC4City::get_commercial_simulator")
    }
    fn get_crime_simulator(&self) -> Option<Rc<dyn CrimeSimulatorInterface>> {
        unimplemented!("ISC4City::get_crime_simulator")
    }
    fn get_demand_simulator(&self) -> Option<Rc<dyn DemandSimulatorInterface>> {
        unimplemented!("ISC4City::get_demand_simulator")
    }
    fn get_fire_protection_simulator(&self) -> Option<Rc<dyn FireProtectionSimulatorInterface>> {
        unimplemented!("ISC4City::get_fire_protection_simulator")
    }
    fn get_flammability_simulator(&self) -> Option<Rc<dyn FlammabilitySimulatorInterface>> {
        unimplemented!("ISC4City::get_flammability_simulator")
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        unimplemented!("ISC4City::get_flora_simulator")
    }
    fn get_industrial_simulator(&self) -> Option<Rc<dyn IndustrialSimulatorInterface>> {
        unimplemented!("ISC4City::get_industrial_simulator")
    }
    fn get_land_value_simulator(&self) -> Option<Rc<dyn LandValueSimulatorInterface>> {
        unimplemented!("ISC4City::get_land_value_simulator")
    }
    fn get_neighbors_simulator(&self) -> Option<Rc<dyn NeighborsSimulatorInterface>> {
        unimplemented!("ISC4City::get_neighbors_simulator")
    }
    fn get_ordinance_simulator(&self) -> Option<Rc<dyn OrdinanceSimulatorInterface>> {
        unimplemented!("ISC4City::get_ordinance_simulator")
    }
    fn get_plumbing_simulator(&self) -> Option<Rc<dyn PlumbingSimulatorInterface>> {
        unimplemented!("ISC4City::get_plumbing_simulator")
    }
    fn get_police_simulator(&self) -> Option<Rc<dyn PoliceSimulatorInterface>> {
        unimplemented!("ISC4City::get_police_simulator")
    }
    fn get_pollution_simulator(&self) -> Option<Rc<dyn PollutionSimulatorInterface>> {
        unimplemented!("ISC4City::get_pollution_simulator")
    }
    fn get_power_simulator(&self) -> Option<Rc<dyn PowerSimulatorInterface>> {
        unimplemented!("ISC4City::get_power_simulator")
    }
    fn get_residential_simulator(&self) -> Option<Rc<dyn ResidentialSimulatorInterface>> {
        unimplemented!("ISC4City::get_residential_simulator")
    }
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        unimplemented!("ISC4City::get_traffic_simulator")
    }
    fn get_weather_simulator(&self) -> Option<Rc<dyn WeatherSimulatorInterface>> {
        unimplemented!("ISC4City::get_weather_simulator")
    }
    fn get_my_sim_agent_simulator(&self) -> Option<Rc<dyn MySimAgentSimulatorInterface>> {
        unimplemented!("ISC4City::get_my_sim_agent_simulator")
    }
    fn get_disaster_layer(&self) -> Option<Rc<dyn DisasterLayerInterface>> {
        unimplemented!("ISC4City::get_disaster_layer")
    }
    fn get_civic_building_simulator(&self) -> Option<Rc<dyn CivicBuildingSimulatorInterface>> {
        unimplemented!("ISC4City::get_civic_building_simulator")
    }
    fn get_park_manager(&self) -> Option<Rc<dyn ParkManagerInterface>> {
        unimplemented!("ISC4City::get_park_manager")
    }
    fn get_zone_developer(&self) -> Option<Rc<dyn ZoneDeveloperInterface>> {
        unimplemented!("ISC4City::get_zone_developer")
    }
    fn get_seaport_developer(&self) -> Option<Rc<dyn SeaportDeveloperInterface>> {
        unimplemented!("ISC4City::get_seaport_developer")
    }
    fn get_airport_developer(&self) -> Option<Rc<dyn AirportDeveloperInterface>> {
        unimplemented!("ISC4City::get_airport_developer")
    }
    fn get_landfill_developer(&self) -> Option<Rc<dyn LandfillDeveloperInterface>> {
        unimplemented!("ISC4City::get_landfill_developer")
    }
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        unimplemented!("ISC4City::get_lot_developer")
    }
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        unimplemented!("ISC4City::get_tract_developer")
    }
    fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
        unimplemented!("ISC4City::get_advisor_system")
    }
    fn get_tutorial_system(&self) -> Option<Rc<dyn TutorialSystemInterface>> {
        unimplemented!("ISC4City::get_tutorial_system")
    }
    fn get_surface_water(&self) -> Option<Rc<dyn SurfaceWaterInterface>> {
        unimplemented!("ISC4City::get_surface_water")
    }
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        unimplemented!("ISC4City::get_terrain")
    }
    fn get_effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        unimplemented!("ISC4City::get_effects_manager")
    }
    fn get24_hour_clock(&self) -> Option<Rc<dyn TwentyFourHourClockInterface>> {
        unimplemented!("ISC4City::get24_hour_clock")
    }
    fn get_city_size_type(&self) -> i32 {
        unimplemented!("ISC4City::get_city_size_type")
    }
    fn set_size(&self, _width: f32, _height: f32) -> bool {
        unimplemented!("ISC4City::set_size")
    }
    fn size_x(&self) -> f32 {
        unimplemented!("ISC4City::size_x")
    }
    fn size_z(&self) -> f32 {
        unimplemented!("ISC4City::size_z")
    }
    fn cell_width_x(&self) -> f32 {
        unimplemented!("ISC4City::cell_width_x")
    }
    fn cell_width_z(&self) -> f32 {
        unimplemented!("ISC4City::cell_width_z")
    }
    fn cell_count_x(&self) -> i32 {
        self.cx.get()
    }
    fn cell_count_z(&self) -> i32 {
        self.cz.get()
    }
    fn position_to_cell(&self, x: f32, z: f32, cell_x_out: &mut i32, cell_z_out: &mut i32) {
        SCF_OUT.with(|o| {
            let _ = write!(o.borrow_mut(), " ptc {:08x} {:08x}", x.to_bits(), z.to_bits());
        });
        *cell_x_out = (x * 0.0625f32).trunc_sat::<i32>();
        *cell_z_out = (z * 0.0625f32).trunc_sat::<i32>();
    }
    fn cell_corner_to_position(&self, _cell_x: i32, _cell_z: i32, _x_out: &mut f32, _z_out: &mut f32) {
        unimplemented!("ISC4City::cell_corner_to_position")
    }
    fn cell_center_to_position(&self, _cell_x: i32, _cell_z: i32, _x_out: &mut f32, _z_out: &mut f32) {
        unimplemented!("ISC4City::cell_center_to_position")
    }
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("ISC4City::location_is_in_bounds")
    }
    fn cell_is_in_bounds(&self, _x: i32, _z: i32) -> bool {
        unimplemented!("ISC4City::cell_is_in_bounds")
    }
    fn cell_corner_is_in_bounds(&self, _x: i32, _z: i32) -> bool {
        unimplemented!("ISC4City::cell_corner_is_in_bounds")
    }
    fn toggle_simulation_mode(&self) {
        unimplemented!("ISC4City::toggle_simulation_mode")
    }
    fn is_in_city_time_simulation_mode(&self) -> bool {
        unimplemented!("ISC4City::is_in_city_time_simulation_mode")
    }
    fn enable_save(&self) {
        unimplemented!("ISC4City::enable_save")
    }
    fn disable_save(&self) {
        unimplemented!("ISC4City::disable_save")
    }
    fn is_save_disabled(&self) -> bool {
        unimplemented!("ISC4City::is_save_disabled")
    }
    fn ui_increase_lock_count(&self) {
        unimplemented!("ISC4City::ui_increase_lock_count")
    }
    fn ui_decrease_lock_count(&self) {
        unimplemented!("ISC4City::ui_decrease_lock_count")
    }
    fn ui_get_lock_count(&self) -> i32 {
        unimplemented!("ISC4City::ui_get_lock_count")
    }
    fn save_obliterated(&self, _persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unimplemented!("ISC4City::save_obliterated")
    }
}
impl NetworkOccupantInterface for Fake {
    fn init(&self, _values: &[[f32; 3]; 4]) -> bool {
        unimplemented!("ISC4NetworkOccupant::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::shutdown")
    }
    fn is_managed_globally(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_managed_globally")
    }
    fn check_for_retrofit(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::check_for_retrofit")
    }
    fn set_retrofit_flag(&self, _retrofit_flag: bool) {
        unimplemented!("ISC4NetworkOccupant::set_retrofit_flag")
    }
    fn has_network_flag(&self, _network_flag: u32) -> bool {
        unimplemented!("ISC4NetworkOccupant::has_network_flag")
    }
    fn has_any_network_flag(&self, flags: u32) -> bool {
        self.flag.get() & flags != 0
    }
    fn set_network_flag(&self, _network_flag: u32) {
        unimplemented!("ISC4NetworkOccupant::set_network_flag")
    }
    fn clear_network_flag(&self, _network_flag: u32) {
        unimplemented!("ISC4NetworkOccupant::clear_network_flag")
    }
    fn get_network_flag(&self) -> u32 {
        self.flag.get()
    }
    fn get_connection_node_edge_types(
        &self,
        _out_first_edge_types: &mut u32,
        _out_second_edge_types: &mut u32,
    ) -> bool {
        unimplemented!("ISC4NetworkOccupant::get_connection_node_edge_types")
    }
    fn set_connection_node_edge_types(&self, _first_edge_types: u32, _second_edge_types: u32) {
        unimplemented!("ISC4NetworkOccupant::set_connection_node_edge_types")
    }
    fn get_connection_path_id_override(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_connection_path_id_override")
    }
    fn set_connection_path_id_override(&self, _path_id_override: u32) {
        unimplemented!("ISC4NetworkOccupant::set_connection_path_id_override")
    }
    fn is_immovable(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_immovable")
    }
    fn set_immovable(&self, _immovable: bool) {
        unimplemented!("ISC4NetworkOccupant::set_immovable")
    }
    fn is_usable(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_usable")
    }
    fn set_usable(&self, _usable: bool) {
        unimplemented!("ISC4NetworkOccupant::set_usable")
    }
    fn is_placed(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_placed")
    }
    fn is_of_type(&self, _network_type: NetworkManager_eNetworkType) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_of_type")
    }
    fn piece_id(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::piece_id")
    }
    fn get_rotation(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_rotation")
    }
    fn get_flip(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::get_flip")
    }
    fn get_rotation_and_flip(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_rotation_and_flip")
    }
    fn set_variation(&self, _variation: u8) {
        unimplemented!("ISC4NetworkOccupant::set_variation")
    }
    fn get_variation(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_variation")
    }
    fn set_under_texture(&self, _under_texture: u32) {
        unimplemented!("ISC4NetworkOccupant::set_under_texture")
    }
    fn set_quad_draw(&self, _piece_id: u32, _rotation: u8) {
        unimplemented!("ISC4NetworkOccupant::set_quad_draw")
    }
    fn add_part(&self, _vertices: &[[f32; 3]], _tex_coords: &[[f32; 2]], _indices: &[u32; 3], _part_word: u32) {
        unimplemented!("ISC4NetworkOccupant::add_part")
    }
    fn has_view_dependent_model(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::has_view_dependent_model")
    }
    fn get_model_instances(
        &self,
        _zoom: i32,
        _rotation: i32,
        _out_models: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        _max_count: i32,
        _out_count: &mut i32,
    ) -> bool {
        unimplemented!("ISC4NetworkOccupant::get_model_instances")
    }
    fn get_vertex_heights(&self, _out_heights: &mut [f32; 4]) {
        unimplemented!("ISC4NetworkOccupant::get_vertex_heights")
    }
    fn get_vertex_height(&self, _corner_index: i32) -> f32 {
        unimplemented!("ISC4NetworkOccupant::get_vertex_height")
    }
    fn set_vertex_heights(&self, _heights: &[f32; 4]) {
        unimplemented!("ISC4NetworkOccupant::set_vertex_heights")
    }
    fn set_edge_types_flag(&self, _network_type: NetworkManager_eNetworkType, _edge_types_flag: u32) {
        unimplemented!("ISC4NetworkOccupant::set_edge_types_flag")
    }
    fn get_edge_types_flag(&self, _network_type: NetworkManager_eNetworkType) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_edge_types_flag")
    }
    fn set_edge_type(&self, _network_type: NetworkManager_eNetworkType, _edge_value: i32, _edge_option: u8) {
        unimplemented!("ISC4NetworkOccupant::set_edge_type")
    }
    fn get_active_edges(&self) -> i32 {
        self.edges.get()
    }
    fn get_active_edges_for_type(&self, _network_type: NetworkManager_eNetworkType) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_active_edges_for_type")
    }
    fn get_active_edges_for_type_no_group(&self, _network_type: NetworkManager_eNetworkType) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_active_edges_for_type_no_group")
    }
    fn get_grouped_edges(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_grouped_edges")
    }
    fn set_edge_store(&self, _edge_connection_store: &EdgeConnectionStore) {
        unimplemented!("ISC4NetworkOccupant::set_edge_store")
    }
    fn get_edge_store(&self) -> Rc<EdgeConnectionStore> {
        unimplemented!("ISC4NetworkOccupant::get_edge_store")
    }
    fn mark_lighting_update_needed(&self) {
        unimplemented!("ISC4NetworkOccupant::mark_lighting_update_needed")
    }
    fn connects_to_neighbor(&self, _dir: i32, _network_type: NetworkManager_eNetworkType) -> bool {
        unimplemented!("ISC4NetworkOccupant::connects_to_neighbor")
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        unimplemented!("ISC4NetworkOccupant::as_occupant")
    }
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        unimplemented!("ISC4NetworkOccupant::get_path_info")
    }
    fn release_path_info(&self) {
        unimplemented!("ISC4NetworkOccupant::release_path_info")
    }
    fn set_path_id_override(&self, _path_id_override: u32) {
        unimplemented!("ISC4NetworkOccupant::set_path_id_override")
    }
    fn get_path_id_override(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_path_id_override")
    }
    fn path_connection_exists(&self, _path_type: PathInfoPathType, _entry: u8, _exit: u8) -> i32 {
        unimplemented!("ISC4NetworkOccupant::path_connection_exists")
    }
    fn add_path_connection(&self, _path_type: PathInfoPathType, _entry: u8, _exit: u8) {
        unimplemented!("ISC4NetworkOccupant::add_path_connection")
    }
    fn is_intersection(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_intersection")
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISC4NetworkOccupant::get_altitude")
    }
    fn get_normal(&self, _x: f32, _z: f32) -> Vector3 {
        unimplemented!("ISC4NetworkOccupant::get_normal")
    }
    fn set_translucency(&self, _on: bool, _alpha: u8) {
        unimplemented!("ISC4NetworkOccupant::set_translucency")
    }
    fn get_occupied_cell(&self, _out_x: &mut u32, _out_z: &mut u32) {
        unimplemented!("ISC4NetworkOccupant::get_occupied_cell")
    }
    fn is_lit(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_lit")
    }
    fn set_lit(&self, _lit: bool) {
        unimplemented!("ISC4NetworkOccupant::set_lit")
    }
    fn can_be_lit(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::can_be_lit")
    }
    fn get_cost_of_demolition(&self) -> i64 {
        unimplemented!("ISC4NetworkOccupant::get_cost_of_demolition")
    }
    fn set_cost_of_demolition(&self, _cost_of_demolition: i64) {
        unimplemented!("ISC4NetworkOccupant::set_cost_of_demolition")
    }
    fn transform_node(&self, _out_position: &mut Vector3) {
        unimplemented!("ISC4NetworkOccupant::transform_node")
    }
    fn is_part_of_the_same_structure(&self, _other_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_part_of_the_same_structure")
    }
    fn get_passage_ceiling(&self, _out_passage_ceiling: &mut f32) -> bool {
        unimplemented!("ISC4NetworkOccupant::get_passage_ceiling")
    }
    fn set_passage_ceiling(&self, _passage_ceiling: f32) {
        unimplemented!("ISC4NetworkOccupant::set_passage_ceiling")
    }
    fn get_one_way_directions(&self) -> i32 {
        unimplemented!("ISC4NetworkOccupant::get_one_way_directions")
    }
    fn set_one_way_directions(&self, _one_way_directions: u8) {
        unimplemented!("ISC4NetworkOccupant::set_one_way_directions")
    }
    fn get_complex_piece_origin(&self, _out_x: &mut i32, _out_z: &mut i32) -> bool {
        unimplemented!("ISC4NetworkOccupant::get_complex_piece_origin")
    }
    fn set_complex_piece_origin(&self, _x: i32, _z: i32) {
        unimplemented!("ISC4NetworkOccupant::set_complex_piece_origin")
    }
    fn is_support_pylon_present(&self) -> bool {
        unimplemented!("ISC4NetworkOccupant::is_support_pylon_present")
    }
}
impl TerrainInterface for Fake {
    fn do_post_city_init(&self) {
        unimplemented!("ISTETerrain::do_post_city_init")
    }
    fn set_terrain_type(&self, _terrain_type: i32) -> bool {
        unimplemented!("ISTETerrain::set_terrain_type")
    }
    fn terrain_type(&self) -> i32 {
        unimplemented!("ISTETerrain::terrain_type")
    }
    fn create_flat_areas(&self, _on: bool) {
        unimplemented!("ISTETerrain::create_flat_areas")
    }
    fn create_shore_cliffs(&self, _on: bool) -> bool {
        unimplemented!("ISTETerrain::create_shore_cliffs")
    }
    fn set_sea_level(&self, _sea_level: f32) -> bool {
        unimplemented!("ISTETerrain::set_sea_level")
    }
    fn change_sea_level(&self, _enable: bool) -> bool {
        unimplemented!("ISTETerrain::change_sea_level")
    }
    fn get_default_terrain_raise_lower_amount(&self) -> f32 {
        unimplemented!("ISTETerrain::get_default_terrain_raise_lower_amount")
    }
    fn change_terrain_level(&self, _a0: bool, _amount: f32) {
        unimplemented!("ISTETerrain::change_terrain_level")
    }
    fn set_altitude_by_index(&self, _vertex_index: i32, _altitude: f32) {
        unimplemented!("ISTETerrain::set_altitude_by_index")
    }
    fn set_altitude_at_vertex(&self, _x: i32, _z: i32, _altitude: f32) {
        unimplemented!("ISTETerrain::set_altitude_at_vertex")
    }
    fn set_altitude_rect(
        &self,
        _out_rect: &mut GridRect<i32>,
        _altitude: f32,
        _redisplay: bool,
        _redisplay_flags: u32,
    ) {
        unimplemented!("ISTETerrain::set_altitude_rect")
    }
    fn lock_altitude(&self, _rect: &mut GridRect<i32>, _lock: bool) {
        unimplemented!("ISTETerrain::lock_altitude")
    }
    fn number_of_water_vertices(&self) -> i32 {
        unimplemented!("ISTETerrain::number_of_water_vertices")
    }
    fn number_of_water_vertices_rect(&self, _rect: &GridRect<i32>) -> i32 {
        unimplemented!("ISTETerrain::number_of_water_vertices_rect")
    }
    fn get_sediment_value(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISTETerrain::get_sediment_value")
    }
    fn start_flood(&self) {
        unimplemented!("ISTETerrain::start_flood")
    }
    fn apply_brush(&self, _brush: u32, _out_brush_parameters: &mut TerrainBrushParameters) -> bool {
        unimplemented!("ISTETerrain::apply_brush")
    }
    fn get_brush_exemplar_id(&self, _brush_type: TerrainBrushTypes, _out_brush_exemplar_id: &mut u32) -> bool {
        unimplemented!("ISTETerrain::get_brush_exemplar_id")
    }
    fn begin_brush_scrub(&self, _brush: u32, _redisplay_flags: u32) {
        unimplemented!("ISTETerrain::begin_brush_scrub")
    }
    fn end_brush_scrub(&self, _brush: u32, _redisplay_flags: u32) {
        unimplemented!("ISTETerrain::end_brush_scrub")
    }
    fn brush_radius(&self, _brush: u32) -> f32 {
        unimplemented!("ISTETerrain::brush_radius")
    }
    fn get_cost_per_brush_application(&self, _brush: u32) -> i64 {
        unimplemented!("ISTETerrain::get_cost_per_brush_application")
    }
    fn get_ui_elements_for_brush(
        &self,
        _brush: u32,
        _out_ui_elements_for_brush: &mut TerrainUIElementsForBrush,
    ) -> bool {
        unimplemented!("ISTETerrain::get_ui_elements_for_brush")
    }
    fn update_wave_producers(&self) {
        unimplemented!("ISTETerrain::update_wave_producers")
    }
    fn is_good_wave_producer_location(&self, _x: f32, _y: f32, _z: f32) -> bool {
        unimplemented!("ISTETerrain::is_good_wave_producer_location")
    }
    fn get_view(&self) -> Option<Rc<dyn TerrainViewInterface>> {
        unimplemented!("ISTETerrain::get_view")
    }
    fn do_lighting(&self, _rect: &GridRect<i32>) {
        unimplemented!("ISTETerrain::do_lighting")
    }
    fn redisplay_terrain_points(
        &self,
        _lighting: bool,
        _shadows: bool,
        _min_point: &GridPoint<i32>,
        _max_point: &GridPoint<i32>,
        _redisplay_flags: u32,
    ) {
        unimplemented!("ISTETerrain::redisplay_terrain_points")
    }
    fn redisplay_terrain_rect(&self, _lighting: bool, _shadows: bool, _rect: &GridRect<i32>, _redisplay_flags: u32) {
        unimplemented!("ISTETerrain::redisplay_terrain_rect")
    }
    fn is_triangulation_flipped(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrain::is_triangulation_flipped")
    }
    fn hide_terrain_cell(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("ISTETerrain::hide_terrain_cell")
    }
    fn hide_even_triangle(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("ISTETerrain::hide_even_triangle")
    }
    fn hide_odd_triangle(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("ISTETerrain::hide_odd_triangle")
    }
    fn is_even_triangle_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrain::is_even_triangle_hidden")
    }
    fn is_odd_triangle_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrain::is_odd_triangle_hidden")
    }
    fn is_whole_cell_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrain::is_whole_cell_hidden")
    }
    fn is_point_hidden(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("ISTETerrain::is_point_hidden")
    }
    fn start_accumulating_texture_updates(&self) {
        unimplemented!("ISTETerrain::start_accumulating_texture_updates")
    }
    fn stop_accumulating_texture_updates(&self) {
        unimplemented!("ISTETerrain::stop_accumulating_texture_updates")
    }
    fn is_accumulating_texture_updates(&self) -> bool {
        unimplemented!("ISTETerrain::is_accumulating_texture_updates")
    }
    fn set_terrain_cell_flags(&self, _x: u32, _z: u32, _flags: u32) -> bool {
        unimplemented!("ISTETerrain::set_terrain_cell_flags")
    }
    fn get_terrain_cell_flags(&self, _x: u32, _z: u32) -> u32 {
        unimplemented!("ISTETerrain::get_terrain_cell_flags")
    }
    fn get_water_surface_display_state(&self) -> bool {
        unimplemented!("ISTETerrain::get_water_surface_display_state")
    }
    fn set_water_surface_display_state(&self, _water_surface_display_state: bool) {
        unimplemented!("ISTETerrain::set_water_surface_display_state")
    }
    fn get_plumbing_info_display_state(&self) -> bool {
        unimplemented!("ISTETerrain::get_plumbing_info_display_state")
    }
    fn set_plumbing_info_display_state(&self, _plumbing_info_display_state: bool) {
        unimplemented!("ISTETerrain::set_plumbing_info_display_state")
    }
    fn begin_long_terrain_operation(&self) {
        unimplemented!("ISTETerrain::begin_long_terrain_operation")
    }
    fn end_long_terrain_operation(&self) {
        unimplemented!("ISTETerrain::end_long_terrain_operation")
    }
    fn reconcile_edges_with_neighboring_cities(&self, _left_edge: bool, _top_edge: bool, _right_edge: bool) {
        unimplemented!("ISTETerrain::reconcile_edges_with_neighboring_cities")
    }
    fn save_obliterated(&self, _persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unimplemented!("ISTETerrain::save_obliterated")
    }
}
impl TerrainMapInterface for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISTETerrainMap::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISTETerrainMap::shutdown")
    }
    fn is_initialized(&self) -> bool {
        unimplemented!("ISTETerrainMap::is_initialized")
    }
    fn cell_width(&self) -> f32 {
        self.w.get()
    }
    fn cell_count_x(&self) -> i32 {
        self.cx.get()
    }
    fn cell_count_z(&self) -> i32 {
        self.cz.get()
    }
    fn get_vert_index(&self, _x: i32, _z: i32) -> i32 {
        unimplemented!("ISTETerrainMap::get_vert_index")
    }
    fn get_vertex(&self, _index: i32, _x: &mut i32, _z: &mut i32) {
        unimplemented!("ISTETerrainMap::get_vertex")
    }
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("ISTETerrainMap::location_is_in_bounds")
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISTETerrainMap::get_altitude")
    }
    fn get_altitude_by_index(&self, _index: i32) -> f32 {
        unimplemented!("ISTETerrainMap::get_altitude_by_index")
    }
    fn get_altitude_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        unimplemented!("ISTETerrainMap::get_altitude_at_vertex")
    }
    fn get_altitudes(&self, _rect: &GridRect<i32>, _out_values: &mut [f32], _row_stride: i64, _col_stride: i64) {
        unimplemented!("ISTETerrainMap::get_altitudes")
    }
    fn get_water_depths(&self, _rect: &GridRect<i32>, _out_values: &mut [f32], _row_stride: i64, _col_stride: i64) {
        unimplemented!("ISTETerrainMap::get_water_depths")
    }
    fn get_cell_corner_altitudes(&self, _x: u32, _z: u32, _out_values: &mut [f32; 4]) {
        unimplemented!("ISTETerrainMap::get_cell_corner_altitudes")
    }
    fn get_max_surface_level(&self, _x: u32, _z: u32) -> f32 {
        unimplemented!("ISTETerrainMap::get_max_surface_level")
    }
    fn get_altitude_at_nearest_grid(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISTETerrainMap::get_altitude_at_nearest_grid")
    }
    fn get_altitude_check_sum(&self, _rect: &GridRect<i32>) -> f32 {
        unimplemented!("ISTETerrainMap::get_altitude_check_sum")
    }
    fn min_height(&self) -> f32 {
        unimplemented!("ISTETerrainMap::min_height")
    }
    fn max_height(&self) -> f32 {
        unimplemented!("ISTETerrainMap::max_height")
    }
    fn min_allowed_height(&self) -> f32 {
        unimplemented!("ISTETerrainMap::min_allowed_height")
    }
    fn max_allowed_height(&self) -> f32 {
        unimplemented!("ISTETerrainMap::max_allowed_height")
    }
    fn get_terrain_grid_index(&self, _x: f32, _z: f32) -> i32 {
        unimplemented!("ISTETerrainMap::get_terrain_grid_index")
    }
    fn get_face_normal(&self, _x: f32, _z: f32, _out_normal: &mut Vector3) {
        unimplemented!("ISTETerrainMap::get_face_normal")
    }
    fn get_lerped_normal(&self, _x: f32, _z: f32, _out_normal: &mut Vector3) {
        unimplemented!("ISTETerrainMap::get_lerped_normal")
    }
    fn get_vertex_normal(&self, _x: u32, _z: u32, _out_normal: &mut Vector3) {
        unimplemented!("ISTETerrainMap::get_vertex_normal")
    }
    fn get_sea_level(&self) -> f32 {
        unimplemented!("ISTETerrainMap::get_sea_level")
    }
    fn get_water_level_by_index(&self, _index: i32) -> f32 {
        unimplemented!("ISTETerrainMap::get_water_level_by_index")
    }
    fn get_water_level_xz(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISTETerrainMap::get_water_level_xz")
    }
    fn get_lerped_water_level(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISTETerrainMap::get_lerped_water_level")
    }
    fn get_water_depth_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        unimplemented!("ISTETerrainMap::get_water_depth_at_vertex")
    }
    fn cell_has_water(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrainMap::cell_has_water")
    }
    fn cell_has_land(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrainMap::cell_has_land")
    }
    fn is_land_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrainMap::is_land_vertex")
    }
    fn is_water_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrainMap::is_water_vertex")
    }
    fn is_sea_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("ISTETerrainMap::is_sea_vertex")
    }
    fn are_sea_vertices(&self, _rect: &GridRect<i32>) -> bool {
        unimplemented!("ISTETerrainMap::are_sea_vertices")
    }
}
impl LotConfigurationInterface for Fake {
    fn get_id(&self) -> i32 {
        unimplemented!("ISC4LotConfiguration::get_id")
    }
    fn get_name(&self, _out_name: &mut EngineString) {
        unimplemented!("ISC4LotConfiguration::get_name")
    }
    fn belongs_to_family(&self, _family_id: u32) -> bool {
        unimplemented!("ISC4LotConfiguration::belongs_to_family")
    }
    fn get_family_id_array(&self) -> Rc<Vec<u32>> {
        unimplemented!("ISC4LotConfiguration::get_family_id_array")
    }
    fn get_size(&self, out_width: &mut u32, out_height: &mut u32) {
        *out_width = self.size.get().0;
        *out_height = self.size.get().1;
    }
    fn get_maximum_slope(&self) -> f32 {
        unimplemented!("ISC4LotConfiguration::get_maximum_slope")
    }
    fn get_minimum_slope(&self) -> f32 {
        unimplemented!("ISC4LotConfiguration::get_minimum_slope")
    }
    fn get_maximum_slope_before_foundation(&self) -> f32 {
        unimplemented!("ISC4LotConfiguration::get_maximum_slope_before_foundation")
    }
    fn get_growth_stage(&self) -> i32 {
        unimplemented!("ISC4LotConfiguration::get_growth_stage")
    }
    fn get_min_building_capacity(&self) -> i32 {
        unimplemented!("ISC4LotConfiguration::get_min_building_capacity")
    }
    fn get_max_building_capacity(&self) -> i32 {
        unimplemented!("ISC4LotConfiguration::get_max_building_capacity")
    }
    fn is_compatible_with_water(&self) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_water")
    }
    fn is_compatible_with_zone_type(&self, _zone_type: i32) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_zone_type")
    }
    fn is_compatible_with_wealth_type(&self, _wealth_type: i32) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_wealth_type")
    }
    fn is_compatible_with_purpose_type(&self, _purpose_type: i32) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_purpose_type")
    }
    fn is_compatible_with_style(&self, _style: u32) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_style")
    }
    fn is_compatible_with_monopoly_piece_use(&self, _monopoly_piece_use: u32) -> bool {
        unimplemented!("ISC4LotConfiguration::is_compatible_with_monopoly_piece_use")
    }
    fn is_do_construction(&self) -> bool {
        unimplemented!("ISC4LotConfiguration::is_do_construction")
    }
    fn get_required_roads(&self, _out_roads: &mut Vec<bool>) {
        unimplemented!("ISC4LotConfiguration::get_required_roads")
    }
    fn get_lot_configuration_object_count(&self) -> u64 {
        unimplemented!("ISC4LotConfiguration::get_lot_configuration_object_count")
    }
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        self.objs.borrow().clone().expect("objs")
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        unimplemented!("ISC4LotConfiguration::get_primary_building_configuration_object")
    }
    fn get_primary_base_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        unimplemented!("ISC4LotConfiguration::get_primary_base_configuration_object")
    }
    fn get_primary_foundation_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        unimplemented!("ISC4LotConfiguration::get_primary_foundation_configuration_object")
    }
    fn has_objects_of_type(&self, _objects_type: i32) -> bool {
        unimplemented!("ISC4LotConfiguration::has_objects_of_type")
    }
    fn get_retaining_wall_id_array(&self) -> Rc<Vec<u32>> {
        unimplemented!("ISC4LotConfiguration::get_retaining_wall_id_array")
    }
    fn get_fence_id_array(&self) -> Rc<Vec<u32>> {
        unimplemented!("ISC4LotConfiguration::get_fence_id_array")
    }
    fn get_fence_segment_position_array(&self) -> Rc<Vec<GridRect<i8>>> {
        unimplemented!("ISC4LotConfiguration::get_fence_segment_position_array")
    }
    fn load(&self, _key: &PersistResourceKey, _value_limit: u8) -> bool {
        unimplemented!("ISC4LotConfiguration::load")
    }
    fn save(&self, _key: &PersistResourceKey, _persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unimplemented!("ISC4LotConfiguration::save")
    }
}
impl LotConfigurationManagerInterface for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISC4LotConfigurationManager::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4LotConfigurationManager::shutdown")
    }
    fn add_lot_configuration(
        &self,
        _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        _allow_replace: bool,
    ) -> bool {
        unimplemented!("ISC4LotConfigurationManager::add_lot_configuration")
    }
    fn add_lot_configuration_by_key(&self, _key: &PersistResourceKey) -> bool {
        unimplemented!("ISC4LotConfigurationManager::add_lot_configuration_by_key")
    }
    fn remove_lot_configuration(&self, _id: u32) -> bool {
        unimplemented!("ISC4LotConfigurationManager::remove_lot_configuration")
    }
    fn get_lot_configuration(&self, id: u32) -> Option<Rc<dyn LotConfigurationInterface>> {
        self.log.borrow_mut().push(format!("mgr.GetLotConfiguration {id:#x}"));
        self.lc.borrow().clone().map(|n| n as Rc<dyn LotConfigurationInterface>)
    }
    fn get_lot_configurations_by_filter(
        &self,
        _out_lot_configurations: &mut UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
        _lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configurations_by_filter")
    }
    fn get_lot_configurations_by_family(
        &self,
        _out_lot_configurations: &mut UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
        _family_id: u32,
    ) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configurations_by_family")
    }
    fn get_lot_configurations_by_size(
        &self,
        _out_lot_configurations: &mut UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
        _min_size: u32,
        _max_size: u32,
    ) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configurations_by_size")
    }
    fn clear_lot_configuration_set(
        &self,
        _out_lot_configurations: &mut UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash>,
    ) {
        unimplemented!("ISC4LotConfigurationManager::clear_lot_configuration_set")
    }
    fn get_lot_configuration_ids_by_filter(
        &self,
        _out_ids: &mut UnorderedSet<u32>,
        _filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configuration_ids_by_filter")
    }
    fn get_lot_configuration_ids_by_family(&self, _out_ids: &mut UnorderedSet<u32>, _family_id: u32) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configuration_ids_by_family")
    }
    fn get_lot_configuration_ids_by_size(
        &self,
        _out_ids: &mut UnorderedSet<u32>,
        _min_size: u32,
        _max_size: u32,
    ) -> u32 {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configuration_ids_by_size")
    }
    fn lot_configuration_has_building_family(
        &self,
        _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        _family_id: u32,
        _out_lot_configuration_object: Option<&mut Option<Rc<LotConfigObject>>>,
    ) -> bool {
        unimplemented!("ISC4LotConfigurationManager::lot_configuration_has_building_family")
    }
    fn lot_configuration_has_building_type(
        &self,
        _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
        _building_type: u32,
        _out_lot_configuration_object: Option<&mut Option<Rc<LotConfigObject>>>,
    ) -> bool {
        unimplemented!("ISC4LotConfigurationManager::lot_configuration_has_building_type")
    }
    fn register_lot_configuration_filter(
        &self,
        _lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) {
        unimplemented!("ISC4LotConfigurationManager::register_lot_configuration_filter")
    }
    fn unregister_lot_configuration_filter(
        &self,
        _lot_configuration_filter: Option<&Rc<dyn LotConfigurationFilterInterface>>,
    ) {
        unimplemented!("ISC4LotConfigurationManager::unregister_lot_configuration_filter")
    }
    fn get_lot_configuration_map(&self) -> Rc<UnorderedMap<u32, Rc<dyn LotConfigurationInterface>>> {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configuration_map")
    }
    fn get_lot_configuration_family_id_set(&self) -> Rc<UnorderedSet<u32>> {
        unimplemented!("ISC4LotConfigurationManager::get_lot_configuration_family_id_set")
    }
    fn create_generic_lot_configuration(
        &self,
        _out_lot_configuration: &mut Option<Rc<dyn LotConfigurationInterface>>,
        _lot_type: u32,
    ) -> bool {
        unimplemented!("ISC4LotConfigurationManager::create_generic_lot_configuration")
    }
    fn fix_lot_configuration(&self, _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>) -> i32 {
        unimplemented!("ISC4LotConfigurationManager::fix_lot_configuration")
    }
    fn get_max_footprint_for_building_families(&self, _family_ids: &[u32], _out_footprint: &mut Rect2D) {
        unimplemented!("ISC4LotConfigurationManager::get_max_footprint_for_building_families")
    }
    fn get_max_footprint_for_flora_families(&self, _flora_ids: &[u32], _out_footprint: &mut Rect2D) {
        unimplemented!("ISC4LotConfigurationManager::get_max_footprint_for_flora_families")
    }
    fn get_max_footprint_for_prop_families(&self, _prop_ids: &[u32], _out_footprint: &mut Rect2D) {
        unimplemented!("ISC4LotConfigurationManager::get_max_footprint_for_prop_families")
    }
    fn get_object_id_array(&self, _lot_configuration_object: Option<&LotConfigObject>, _out_ids: &mut Vec<u32>) {
        unimplemented!("ISC4LotConfigurationManager::get_object_id_array")
    }
}
impl TrafficNetworkMapInterface for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::shutdown")
    }
    fn handle_tuning_parameters_changed(&self) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::handle_tuning_parameters_changed")
    }
    fn choose_weighted_edge(&self, _weights: &[f32; 4], _out_outcome: &mut [u8; 4]) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::choose_weighted_edge")
    }
    fn find_network_occupant(&self, _x: i32, _z: i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unimplemented!("ISC4TrafficNetworkMap::find_network_occupant")
    }
    fn find_network_occupant_at(
        &self,
        _x: i32,
        _z: i32,
        _pos_x: f32,
        _pos_z: f32,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unimplemented!("ISC4TrafficNetworkMap::find_network_occupant_at")
    }
    fn find_network_occupant_by_position(
        &self,
        _position: Option<&Vector3>,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unimplemented!("ISC4TrafficNetworkMap::find_network_occupant_by_position")
    }
    fn find_network_occupant_of_type(
        &self,
        cell_x: i32,
        cell_z: i32,
        network_flags: u32,
        altitude_aware: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.log.borrow_mut().push(format!("tn.Find {cell_x} {cell_z} {network_flags:#x} {altitude_aware}"));
        self.occ.borrow().clone().map(|n| n as Rc<dyn NetworkOccupantInterface>)
    }
    fn find_network_occupant_by_position_of_type(
        &self,
        _position: Option<&Vector3>,
        _network_flags: u32,
        _altitude_aware: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unimplemented!("ISC4TrafficNetworkMap::find_network_occupant_by_position_of_type")
    }
    fn find_network_tile(&self, _x: i32, _z: i32, _pos_x: f32, _pos_z: f32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        unimplemented!("ISC4TrafficNetworkMap::find_network_tile")
    }
    fn get_tile_info_at_cell(&self, _cell_x: i32, _cell_z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        unimplemented!("ISC4TrafficNetworkMap::get_tile_info_at_cell")
    }
    fn safe_get_tile_info_at_cell(&self, _cell_x: i32, _cell_z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        unimplemented!("ISC4TrafficNetworkMap::safe_get_tile_info_at_cell")
    }
    fn get_tile_info_at_neighbor_edge(
        &self,
        _occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _edge_index: u8,
        _forward: bool,
        _path_type: PathInfoPathType,
    ) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        unimplemented!("ISC4TrafficNetworkMap::get_tile_info_at_neighbor_edge")
    }
    fn get_tile_info_by_network(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        unimplemented!("ISC4TrafficNetworkMap::get_tile_info_by_network")
    }
    fn get_visible_cell_rect(&self) -> GridRect<i32> {
        unimplemented!("ISC4TrafficNetworkMap::get_visible_cell_rect")
    }
    fn get_road_altitude(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("ISC4TrafficNetworkMap::get_road_altitude")
    }
    fn get_lane_tick(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _populate_layer: AutomataManager_PopulateLayer,
        _path_type: PathInfoPathType,
        _entry: u8,
        _lane: u8,
    ) -> *mut u32 {
        unimplemented!("ISC4TrafficNetworkMap::get_lane_tick")
    }
    fn get_autos_per_second(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _populate_layer: AutomataManager_PopulateLayer,
        _path_type: PathInfoPathType,
        _entry: u8,
        _lane: u8,
    ) -> *mut f32 {
        unimplemented!("ISC4TrafficNetworkMap::get_autos_per_second")
    }
    fn get_autos_per_second_for_path_type(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _path_type: PathInfoPathType,
    ) -> *mut f32 {
        unimplemented!("ISC4TrafficNetworkMap::get_autos_per_second_for_path_type")
    }
    fn get_automata_count(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _populate_layer: AutomataManager_PopulateLayer,
        _path_type: PathInfoPathType,
        _entry: u8,
        _lane: u8,
    ) -> *mut u32 {
        unimplemented!("ISC4TrafficNetworkMap::get_automata_count")
    }
    fn get_automata_count_by_key(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _populate_layer: AutomataManager_PopulateLayer,
        _key: u32,
    ) -> *mut u32 {
        unimplemented!("ISC4TrafficNetworkMap::get_automata_count_by_key")
    }
    fn get_automata_count_for_path_type(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _path_type: PathInfoPathType,
    ) -> *mut u32 {
        unimplemented!("ISC4TrafficNetworkMap::get_automata_count_for_path_type")
    }
    fn get_surrounding_roads(
        &self,
        _out_network_occupants: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        _max_cells: i32,
        _min_cells: i32,
        _net_flags: u32,
    ) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::get_surrounding_roads")
    }
    fn get_surrounding_roads_in_rect(
        &self,
        _out_network_occupants: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        _rect: &GridRect<i32>,
        _max_cells: i32,
        _min_cells: i32,
        _net_flags: u32,
    ) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::get_surrounding_roads_in_rect")
    }
    fn get_automata_count_for_lane(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _lane: u32,
    ) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::get_automata_count_for_lane")
    }
    fn connection_exists(&self, _x: i32, _z: i32, _a2: u8, _to: u8, _path_type: PathInfoPathType) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::connection_exists")
    }
    fn connection_exists_2(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _a1: u8,
        _to: u8,
        _path_type: PathInfoPathType,
    ) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::connection_exists_2")
    }
    fn enter_network(
        &self,
        _traffic_automaton: &Rc<TrafficAutomaton>,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::enter_network")
    }
    fn exit_network(
        &self,
        _traffic_automaton: &Rc<TrafficAutomaton>,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _old_key: u32,
    ) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::exit_network")
    }
    fn tick_intersections(&self, _dt: f32) {
        unimplemented!("ISC4TrafficNetworkMap::tick_intersections")
    }
    fn check_intersection(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _traffic_automaton: &Rc<TrafficAutomaton>,
        _key: u32,
        _out_distance: &mut f32,
    ) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::check_intersection")
    }
    fn is_intersection(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::is_intersection")
    }
    fn get_intersection_map(&self) -> Rc<TrafficNetworkMap_IntersectionMap> {
        unimplemented!("ISC4TrafficNetworkMap::get_intersection_map")
    }
    fn update_intersection(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        unimplemented!("ISC4TrafficNetworkMap::update_intersection")
    }
    fn switch_stoplight_states(&self, _prop_occupant: Option<&Rc<dyn PropOccupantInterface>>) {
        unimplemented!("ISC4TrafficNetworkMap::switch_stoplight_states")
    }
    fn mark_train_in_cell(&self, _traffic_automaton: &Rc<TrafficAutomaton>, _x: i32, _z: i32) {
        unimplemented!("ISC4TrafficNetworkMap::mark_train_in_cell")
    }
    fn unmark_train_in_cell(&self, _traffic_automaton: &Rc<TrafficAutomaton>, _x: i32, _z: i32) {
        unimplemented!("ISC4TrafficNetworkMap::unmark_train_in_cell")
    }
    fn get_train_junction_path(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>, _entry: u8) -> i32 {
        unimplemented!("ISC4TrafficNetworkMap::get_train_junction_path")
    }
    fn get_train_junction_keys(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _dir: u8,
        _out_keys: &mut Vec<u32>,
        _out_index: &mut u16,
    ) -> usize {
        unimplemented!("ISC4TrafficNetworkMap::get_train_junction_keys")
    }
    fn toggle_train_junction(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::toggle_train_junction")
    }
    fn constrain_point_to_network_tile(&self, _point: &mut Vector3, _flags: u32) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::constrain_point_to_network_tile")
    }
    fn constrain_vector_to_network_tile(&self, _vector: &Vector3, _out_constrained: &mut Vector3, _flags: u32) -> bool {
        unimplemented!("ISC4TrafficNetworkMap::constrain_vector_to_network_tile")
    }
}
impl DemolitionInterface for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISC4Demolition::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4Demolition::shutdown")
    }
    fn set_default_occupant_filter(&self, _occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>) {
        unimplemented!("ISC4Demolition::set_default_occupant_filter")
    }
    fn demolish_region(
        &self,
        allow_lots: bool,
        cell_region: &CellRegion<i32>,
        privilege_type: Demolition_PrivilegeType,
        flags: u32,
        keep_lots: bool,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_cost: Option<&mut i64>,
        out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
        except_occupant: Option<&Rc<dyn OccupantInterface>>,
        min_height: i32,
        max_height: i32,
    ) -> bool {
        self.log.borrow_mut().push(format!(
            "dem {allow_lots} {:?} w{} h{} words{} rows{:?} {} {flags:#x} {keep_lots} {} {} {} {} {min_height} {max_height}",
            (cell_region.bounds.x1, cell_region.bounds.y1, cell_region.bounds.x2, cell_region.bounds.y2),
            cell_region.width,
            cell_region.height,
            cell_region.row_word_count,
            cell_region.rows,
            privilege_type.0,
            occupant_filter.is_some(),
            out_cost.is_some(),
            out_occupants.is_some(),
            except_occupant.is_some()
        ));
        !self.dem_fail.get()
    }
    fn demolish_lots(
        &self,
        _first_pass: bool,
        _lots: &[Rc<dyn LotInterface>],
        _privilege_type: Demolition_PrivilegeType,
        _flags: u32,
        _keep_lots: bool,
        _occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _out_cost: Option<&mut i64>,
        _out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        unimplemented!("ISC4Demolition::demolish_lots")
    }
    fn demolish_occupant(
        &self,
        _first_pass: bool,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        _privilege_type: Demolition_PrivilegeType,
        _flags: u32,
        _out_cost: Option<&mut i64>,
        _keep_lot: bool,
        _out_occupants: Option<&mut Vec<Rc<dyn OccupantInterface>>>,
    ) -> bool {
        unimplemented!("ISC4Demolition::demolish_occupant")
    }
    fn modify_terrain_height(
        &self,
        _first_pass: bool,
        _keep_lot: bool,
        _x1: i32,
        _z1: i32,
        _x2: i32,
        _z2: i32,
        _altitude: f32,
        _lot: Option<&Rc<dyn LotInterface>>,
        _flags: u32,
        _out_cost: Option<&mut i64>,
    ) -> i32 {
        unimplemented!("ISC4Demolition::modify_terrain_height")
    }
    fn do_demolish_occupant_effect(
        &self,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        _flags: u32,
        _lot: Option<&Rc<dyn LotInterface>>,
        _is_source: bool,
        _ex: i32,
        _ey: i32,
    ) {
        unimplemented!("ISC4Demolition::do_demolish_occupant_effect")
    }
    fn do_demolish_group_effect(&self, _flags: u32, _x: i32, _z: i32, _rect: &GridRect<i32>) {
        unimplemented!("ISC4Demolition::do_demolish_group_effect")
    }
}

impl LotManager for Fake {
    fn init(&self) -> bool {
        unimplemented!("ISC4LotManager::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4LotManager::shutdown")
    }
    fn get_lot(&self, _x: i32, _z: i32, _include_pending: bool) -> Option<Rc<dyn LotInterface>> {
        unimplemented!("ISC4LotManager::get_lot")
    }
    fn get_lot_by_position(&self, _vector: &Vector3) -> Option<Rc<dyn LotInterface>> {
        unimplemented!("ISC4LotManager::get_lot_by_position")
    }
    fn get_lots_in_cell_rect(
        &self,
        _out_lots: &mut Vec<Rc<dyn LotInterface>>,
        _x1: i32,
        _z1: i32,
        _x2: i32,
        _z2: i32,
        _include_pending: bool,
    ) {
        unimplemented!("ISC4LotManager::get_lots_in_cell_rect")
    }
    fn get_lots_surrounding_lot(
        &self,
        _lot: Option<&Rc<dyn LotInterface>>,
        _out_lots: &mut Vec<Rc<dyn LotInterface>>,
        _distance: i32,
    ) {
        unimplemented!("ISC4LotManager::get_lots_surrounding_lot")
    }
    fn get_lots_surrounding_lot_at_cell(
        &self,
        _x: i32,
        _z: i32,
        _out_lots: &mut Vec<Rc<dyn LotInterface>>,
        _distance: i32,
    ) -> bool {
        unimplemented!("ISC4LotManager::get_lots_surrounding_lot_at_cell")
    }
    fn get_lots_surrounding_rect(
        &self,
        _rect: &GridRect<i32>,
        _out_lots: &mut Vec<Rc<dyn LotInterface>>,
        _distance: i32,
    ) {
        unimplemented!("ISC4LotManager::get_lots_surrounding_rect")
    }
    fn get_vertices_at_edge_of_lot(&self, _rect: &GridRect<i32>, _edge: i32, _out_rect: &mut GridRect<i32>) {
        unimplemented!("ISC4LotManager::get_vertices_at_edge_of_lot")
    }
    fn get_neighbor_cells_at_edge_of_lot(
        &self,
        _rect: &GridRect<i32>,
        _edge: i32,
        _out_rect: &mut GridRect<i32>,
    ) -> bool {
        unimplemented!("ISC4LotManager::get_neighbor_cells_at_edge_of_lot")
    }
    fn get_random_lot(&self) -> Option<Rc<dyn LotInterface>> {
        unimplemented!("ISC4LotManager::get_random_lot")
    }
    fn get_occupant_lot(&self, _occupant: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        unimplemented!("ISC4LotManager::get_occupant_lot")
    }
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        unimplemented!("ISC4LotManager::get_safe_lot_iterator")
    }
    fn get_lot_count(&self) -> i32 {
        unimplemented!("ISC4LotManager::get_lot_count")
    }
    fn get_lot_savvy_terrain_vertex_altitude(
        &self,
        _x: i32,
        _z: i32,
        _lot: Option<&Rc<dyn LotInterface>>,
        _out_on_lot: Option<&mut bool>,
    ) -> f32 {
        unimplemented!("ISC4LotManager::get_lot_savvy_terrain_vertex_altitude")
    }
    fn get_lot_savvy_terrain_altitude(&self, _x: f32, _z: f32, _out_on_lot: Option<&mut bool>) -> f32 {
        unimplemented!("ISC4LotManager::get_lot_savvy_terrain_altitude")
    }
    fn get_lot_savvy_cell_altitude(&self, _x: i32, _z: i32, _out_on_lot: Option<&mut bool>) -> f32 {
        unimplemented!("ISC4LotManager::get_lot_savvy_cell_altitude")
    }
    fn can_create_lot(
        &self,
        _x: i32,
        _z: i32,
        _width: i32,
        _height: i32,
        _is_residential: bool,
        _is_zone_check: bool,
        _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        unimplemented!("ISC4LotManager::can_create_lot")
    }
    fn can_create_plopped_lot(
        &self,
        rect: GridRect<i32>,
        facing: i32,
        lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        self.log.borrow_mut().push(format!(
            "lm.CanCreatePloppedLot {} {} {} {} {facing} {}",
            rect.x1,
            rect.y1,
            rect.x2,
            rect.y2,
            lot_configuration.is_some()
        ));
        self.ret.get()
    }
    fn create_lot_if_possible(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _depth: i32,
        _facing: i32,
        _out_lot: &mut Option<Rc<dyn LotInterface>>,
        _ignore_buildings: bool,
        _ignore_terrain: bool,
        _configuration: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        unimplemented!("ISC4LotManager::create_lot_if_possible")
    }
    fn create_lot(
        &self,
        _x: i32,
        _z: i32,
        _width: i32,
        _height: i32,
        _facing: i32,
        _out_lot: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        unimplemented!("ISC4LotManager::create_lot")
    }
    fn delete_lot(&self, _lot: Option<&Rc<dyn LotInterface>>) {
        unimplemented!("ISC4LotManager::delete_lot")
    }
    fn delete_lots(&self, _min_x: i32, _min_y: i32, _max_x: i32, _max_y: i32) {
        unimplemented!("ISC4LotManager::delete_lots")
    }
    fn get_lot_vertex_altitude_adjustment_range(&self, _x: i32, _z: i32, _out_low: &mut f32, _out_high: &mut f32) {
        unimplemented!("ISC4LotManager::get_lot_vertex_altitude_adjustment_range")
    }
    fn get_maximum_capacity_grid(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unimplemented!("ISC4LotManager::get_maximum_capacity_grid")
    }
}

/// Describes how `CanDemolishLot` builds its demolition region. The region covers the rectangle, with width `x2+1-x1` and height `y2+1-y1`.
/// Each row uses `(h>>5) + (h&31 != 0)` words, which is `h/32` rounded up. All words are set to -1.
/// It then calls `DemolishRegion(0, &r, 1, f1f8 == 242 ? 0x800 : 0x2800, 1, 0, cost, 0, 0, 0, 0)`.
#[test]
fn can_demolish_lot_region_and_args() {
    let dem = Rc::new(Fake::default());
    ctx().set_demolition(Some(dem.clone()));
    let t = ViewInputControlPlaceLot::new(0, 0, 0, false);
    let mut cost = 0i64;
    let r = GridRect { x1: 3, y1: 4, x2: 4, y2: 36 };
    assert!(t.can_demolish_lot(None, &Vector3::default(), 0, &r, Some(&mut cost)));
    t.put_view_id(242);
    let r2 = GridRect { x1: 0, y1: 0, x2: 0, y2: 31 };
    t.can_demolish_lot(None, &Vector3::default(), 0, &r2, None);
    let log = dem.log.borrow();
    assert_eq!(
        log[0],
        format!(
            "dem false (3, 4, 4, 36) w2 h33 words2 rows{:?} 1 0x2800 true false true false false 0 0",
            vec![vec![u32::MAX; 2]; 2]
        )
    );
    assert_eq!(
        log[1],
        format!(
            "dem false (0, 0, 0, 31) w1 h32 words1 rows{:?} 1 0x800 true false false false false 0 0",
            vec![vec![u32::MAX; 1]; 1]
        )
    );
}

// Test T-App-07: SetConstraintFeedback.

thread_local! {
    static SCF_OUT: RefCell<String> = RefCell::new(String::new());
}
