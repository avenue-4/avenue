//! Checks `GetAltitudeVariance` and `GetZoningCost` using a script with generic stubs: the terrain's `GetAltitude` and `GetSeaLevel` are stubbed, and because the cell-center-to-position helper writes nothing, the altitude is simply the stub's constant.
use super::*;

struct FakeCity;
struct FakeTerrainInterface {
    alt: f32,
    sea: f32,
}
macro_rules! unk {
    ($t:ty) => {
        impl Object for $t {}
    };
}
unk!(FakeCity);
unk!(FakeTerrainInterface);
impl CityInterface for FakeCity {
    fn init(&self) -> bool {
        unimplemented!("init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("shutdown")
    }
    fn get_city_serial_number(&self) -> i32 {
        unimplemented!("get_city_serial_number")
    }
    fn set_city_serial_number(&self, _city_serial_number: u32) {
        unimplemented!("set_city_serial_number")
    }
    fn get_new_occupant_serial_number(&self) -> i32 {
        unimplemented!("get_new_occupant_serial_number")
    }
    fn get_original_language_and_country(&self, _out_language: &mut i32, _out_country: &mut i32) -> bool {
        unimplemented!("get_original_language_and_country")
    }
    fn get_last_language_and_country(&self, _out_language: &mut i32, _out_country: &mut i32) -> bool {
        unimplemented!("get_last_language_and_country")
    }
    fn get_city_save_file_path(&self, _out_path: &mut EngineString) {
        unimplemented!("get_city_save_file_path")
    }
    fn set_city_save_file_path(&self, _path: &EngineString) {
        unimplemented!("set_city_save_file_path")
    }
    fn get_city_name(&self, _out_name: &mut EngineString) {
        unimplemented!("get_city_name")
    }
    fn set_city_name(&self, _name: &EngineString) {
        unimplemented!("set_city_name")
    }
    fn get_city_name_changed(&self) -> bool {
        unimplemented!("get_city_name_changed")
    }
    fn set_city_name_changed(&self, _changed: bool) {
        unimplemented!("set_city_name_changed")
    }
    fn get_mayor_name(&self, _out_name: &mut EngineString) {
        unimplemented!("get_mayor_name")
    }
    fn set_mayor_name(&self, _name: &EngineString) {
        unimplemented!("set_mayor_name")
    }
    fn get_city_description(&self, _out_description: &mut EngineString) {
        unimplemented!("get_city_description")
    }
    fn set_city_description(&self, _description: &EngineString) {
        unimplemented!("set_city_description")
    }
    fn get_birth_date(&self) -> i32 {
        unimplemented!("get_birth_date")
    }
    fn set_birth_date(&self, _birth_date: u32) {
        unimplemented!("set_birth_date")
    }
    fn get_established(&self) -> bool {
        unimplemented!("get_established")
    }
    fn set_established(&self, _established: bool) {
        unimplemented!("set_established")
    }
    fn get_difficulty_level(&self) -> i32 {
        unimplemented!("get_difficulty_level")
    }
    fn set_difficulty_level(&self, _difficulty_level: City_DifficultyLevel) {
        unimplemented!("set_difficulty_level")
    }
    fn get_world_position(&self, _out_x: &mut f32, _out_z: &mut f32) {
        unimplemented!("get_world_position")
    }
    fn set_world_position(&self, _x: f32, _z: f32) {
        unimplemented!("set_world_position")
    }
    fn get_world_base_elevation(&self) -> f32 {
        unimplemented!("get_world_base_elevation")
    }
    fn set_world_base_elevation(&self, _base_elevation: f32) {
        unimplemented!("set_world_base_elevation")
    }
    fn get_world_hemisphere(&self) -> i32 {
        unimplemented!("get_world_hemisphere")
    }
    fn get_demolition_utility(&self) -> Option<Rc<dyn DemolitionInterface>> {
        unimplemented!("get_demolition_utility")
    }
    fn get_history_warehouse(&self) -> Option<Rc<dyn HistoryWarehouseInterface>> {
        unimplemented!("get_history_warehouse")
    }
    fn get_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        unimplemented!("get_lot_manager")
    }
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        unimplemented!("get_occupant_manager")
    }
    fn get_prop_manager(&self) -> Option<Rc<dyn PropManagerInterface>> {
        unimplemented!("get_prop_manager")
    }
    fn get_zone_manager(&self) -> Option<Rc<dyn ZoneManagerInterface>> {
        unimplemented!("get_zone_manager")
    }
    fn get_lot_configuration_manager(&self) -> Option<Rc<dyn LotConfigurationManagerInterface>> {
        unimplemented!("get_lot_configuration_manager")
    }
    fn get_network_manager(&self) -> Option<Rc<dyn NetworkManagerInterface>> {
        unimplemented!("get_network_manager")
    }
    fn get_dispatch_manager(&self) -> Option<Rc<dyn DispatchManagerInterface>> {
        unimplemented!("get_dispatch_manager")
    }
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        unimplemented!("get_traffic_network")
    }
    fn get_prop_developer(&self) -> Option<Rc<dyn PropDeveloperInterface>> {
        unimplemented!("get_prop_developer")
    }
    fn get_network_lot_manager(&self) -> Option<Rc<dyn NetworkLotManagerInterface>> {
        unimplemented!("get_network_lot_manager")
    }
    fn get_vehicle_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("get_vehicle_manager")
    }
    fn get_pedestrian_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("get_pedestrian_manager")
    }
    fn get_aircraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("get_aircraft_manager")
    }
    fn get_watercraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        unimplemented!("get_watercraft_manager")
    }
    fn get_automata_controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        unimplemented!("get_automata_controller_manager")
    }
    fn get_automata_script_system(&self) -> Option<Rc<dyn AutomataScriptSystemInterface>> {
        unimplemented!("get_automata_script_system")
    }
    fn get_city_situation_manager(&self) -> Option<Rc<dyn CitySituationManagerInterface>> {
        unimplemented!("get_city_situation_manager")
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        unimplemented!("get_simulator")
    }
    fn get_aura_simulator(&self) -> Option<Rc<dyn AuraSimulatorInterface>> {
        unimplemented!("get_aura_simulator")
    }
    fn get_budget_simulator(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
        unimplemented!("get_budget_simulator")
    }
    fn get_building_development_simulator(&self) -> Option<Rc<dyn BuildingDevelopmentSimulatorInterface>> {
        unimplemented!("get_building_development_simulator")
    }
    fn get_commercial_simulator(&self) -> Option<Rc<dyn CommercialSimulatorInterface>> {
        unimplemented!("get_commercial_simulator")
    }
    fn get_crime_simulator(&self) -> Option<Rc<dyn CrimeSimulatorInterface>> {
        unimplemented!("get_crime_simulator")
    }
    fn get_demand_simulator(&self) -> Option<Rc<dyn DemandSimulatorInterface>> {
        unimplemented!("get_demand_simulator")
    }
    fn get_fire_protection_simulator(&self) -> Option<Rc<dyn FireProtectionSimulatorInterface>> {
        unimplemented!("get_fire_protection_simulator")
    }
    fn get_flammability_simulator(&self) -> Option<Rc<dyn FlammabilitySimulatorInterface>> {
        unimplemented!("get_flammability_simulator")
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        unimplemented!("get_flora_simulator")
    }
    fn get_industrial_simulator(&self) -> Option<Rc<dyn IndustrialSimulatorInterface>> {
        unimplemented!("get_industrial_simulator")
    }
    fn get_land_value_simulator(&self) -> Option<Rc<dyn LandValueSimulatorInterface>> {
        unimplemented!("get_land_value_simulator")
    }
    fn get_neighbors_simulator(&self) -> Option<Rc<dyn NeighborsSimulatorInterface>> {
        unimplemented!("get_neighbors_simulator")
    }
    fn get_ordinance_simulator(&self) -> Option<Rc<dyn OrdinanceSimulatorInterface>> {
        unimplemented!("get_ordinance_simulator")
    }
    fn get_plumbing_simulator(&self) -> Option<Rc<dyn PlumbingSimulatorInterface>> {
        unimplemented!("get_plumbing_simulator")
    }
    fn get_police_simulator(&self) -> Option<Rc<dyn PoliceSimulatorInterface>> {
        unimplemented!("get_police_simulator")
    }
    fn get_pollution_simulator(&self) -> Option<Rc<dyn PollutionSimulatorInterface>> {
        unimplemented!("get_pollution_simulator")
    }
    fn get_power_simulator(&self) -> Option<Rc<dyn PowerSimulatorInterface>> {
        unimplemented!("get_power_simulator")
    }
    fn get_residential_simulator(&self) -> Option<Rc<dyn ResidentialSimulatorInterface>> {
        unimplemented!("get_residential_simulator")
    }
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        unimplemented!("get_traffic_simulator")
    }
    fn get_weather_simulator(&self) -> Option<Rc<dyn WeatherSimulatorInterface>> {
        unimplemented!("get_weather_simulator")
    }
    fn get_my_sim_agent_simulator(&self) -> Option<Rc<dyn MySimAgentSimulatorInterface>> {
        unimplemented!("get_my_sim_agent_simulator")
    }
    fn get_disaster_layer(&self) -> Option<Rc<dyn DisasterLayerInterface>> {
        unimplemented!("get_disaster_layer")
    }
    fn get_civic_building_simulator(&self) -> Option<Rc<dyn CivicBuildingSimulatorInterface>> {
        unimplemented!("get_civic_building_simulator")
    }
    fn get_park_manager(&self) -> Option<Rc<dyn ParkManagerInterface>> {
        unimplemented!("get_park_manager")
    }
    fn get_zone_developer(&self) -> Option<Rc<dyn ZoneDeveloperInterface>> {
        unimplemented!("get_zone_developer")
    }
    fn get_seaport_developer(&self) -> Option<Rc<dyn SeaportDeveloperInterface>> {
        unimplemented!("get_seaport_developer")
    }
    fn get_airport_developer(&self) -> Option<Rc<dyn AirportDeveloperInterface>> {
        unimplemented!("get_airport_developer")
    }
    fn get_landfill_developer(&self) -> Option<Rc<dyn LandfillDeveloperInterface>> {
        unimplemented!("get_landfill_developer")
    }
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        unimplemented!("get_lot_developer")
    }
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        unimplemented!("get_tract_developer")
    }
    fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
        unimplemented!("get_advisor_system")
    }
    fn get_tutorial_system(&self) -> Option<Rc<dyn TutorialSystemInterface>> {
        unimplemented!("get_tutorial_system")
    }
    fn get_surface_water(&self) -> Option<Rc<dyn SurfaceWaterInterface>> {
        unimplemented!("get_surface_water")
    }
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        unimplemented!("get_terrain")
    }
    fn get_effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        unimplemented!("get_effects_manager")
    }
    fn get24_hour_clock(&self) -> Option<Rc<dyn TwentyFourHourClockInterface>> {
        unimplemented!("get24_hour_clock")
    }
    fn get_city_size_type(&self) -> i32 {
        unimplemented!("get_city_size_type")
    }
    fn set_size(&self, _width: f32, _height: f32) -> bool {
        unimplemented!("set_size")
    }
    fn size_x(&self) -> f32 {
        unimplemented!("size_x")
    }
    fn size_z(&self) -> f32 {
        unimplemented!("size_z")
    }
    fn cell_width_x(&self) -> f32 {
        unimplemented!("cell_width_x")
    }
    fn cell_width_z(&self) -> f32 {
        unimplemented!("cell_width_z")
    }
    fn cell_count_x(&self) -> i32 {
        unimplemented!("cell_count_x")
    }
    fn cell_count_z(&self) -> i32 {
        unimplemented!("cell_count_z")
    }
    fn position_to_cell(&self, _x: f32, _z: f32, _out_x: &mut i32, _out_z: &mut i32) {
        unimplemented!("position_to_cell")
    }
    fn cell_corner_to_position(&self, _x: i32, _z: i32, _out_x: &mut f32, _out_z: &mut f32) {
        unimplemented!("cell_corner_to_position")
    }
    fn cell_center_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        let _ = (x, z, out_x, out_z);
    }
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("location_is_in_bounds")
    }
    fn cell_is_in_bounds(&self, _x: i32, _z: i32) -> bool {
        unimplemented!("cell_is_in_bounds")
    }
    fn cell_corner_is_in_bounds(&self, _x: i32, _z: i32) -> bool {
        unimplemented!("cell_corner_is_in_bounds")
    }
    fn toggle_simulation_mode(&self) {
        unimplemented!("toggle_simulation_mode")
    }
    fn is_in_city_time_simulation_mode(&self) -> bool {
        unimplemented!("is_in_city_time_simulation_mode")
    }
    fn enable_save(&self) {
        unimplemented!("enable_save")
    }
    fn disable_save(&self) {
        unimplemented!("disable_save")
    }
    fn is_save_disabled(&self) -> bool {
        unimplemented!("is_save_disabled")
    }
    fn ui_increase_lock_count(&self) {
        unimplemented!("ui_increase_lock_count")
    }
    fn ui_decrease_lock_count(&self) {
        unimplemented!("ui_decrease_lock_count")
    }
    fn ui_get_lock_count(&self) -> i32 {
        unimplemented!("ui_get_lock_count")
    }
    fn save_obliterated(&self, _persist_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unimplemented!("save_obliterated")
    }
}
impl TerrainMapInterface for FakeTerrainInterface {
    fn init(&self) -> bool {
        unimplemented!("init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("shutdown")
    }
    fn is_initialized(&self) -> bool {
        unimplemented!("is_initialized")
    }
    fn cell_width(&self) -> f32 {
        unimplemented!("cell_width")
    }
    fn cell_count_x(&self) -> i32 {
        unimplemented!("cell_count_x")
    }
    fn cell_count_z(&self) -> i32 {
        unimplemented!("cell_count_z")
    }
    fn get_vert_index(&self, _x: i32, _z: i32) -> i32 {
        unimplemented!("get_vert_index")
    }
    fn get_vertex(&self, _vertex_index: i32, _out_x: &mut i32, _out_z: &mut i32) {
        unimplemented!("get_vertex")
    }
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("location_is_in_bounds")
    }
    fn get_altitude(&self, x: f32, z: f32) -> f32 {
        let _ = (x, z);
        self.alt
    }
    fn get_altitude_by_index(&self, _index: i32) -> f32 {
        unimplemented!("get_altitude_by_index")
    }
    fn get_altitude_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        unimplemented!("get_altitude_at_vertex")
    }
    fn get_altitudes(&self, _rect: &GridRect<i32>, _out_values: &mut [f32], _row_stride: i64, _col_stride: i64) {
        unimplemented!("get_altitudes")
    }
    fn get_cell_corner_altitudes(&self, x: u32, z: u32, out_values: &mut [f32; 4]) {
        let _ = (x, z, out_values);
        unimplemented!("get_cell_corner_altitudes")
    }
    fn get_water_depths(&self, _rect: &GridRect<i32>, _out_values: &mut [f32], _row_stride: i64, _col_stride: i64) {
        unimplemented!("get_water_depths")
    }
    fn get_max_surface_level(&self, _x: u32, _z: u32) -> f32 {
        unimplemented!("get_max_surface_level")
    }
    fn get_altitude_at_nearest_grid(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("get_altitude_at_nearest_grid")
    }
    fn get_altitude_check_sum(&self, _rect: &GridRect<i32>) -> f32 {
        unimplemented!("get_altitude_check_sum")
    }
    fn min_height(&self) -> f32 {
        unimplemented!("min_height")
    }
    fn max_height(&self) -> f32 {
        unimplemented!("max_height")
    }
    fn min_allowed_height(&self) -> f32 {
        unimplemented!("min_allowed_height")
    }
    fn max_allowed_height(&self) -> f32 {
        unimplemented!("max_allowed_height")
    }
    fn get_terrain_grid_index(&self, _x: f32, _z: f32) -> i32 {
        unimplemented!("get_terrain_grid_index")
    }
    fn get_face_normal(&self, _x: f32, _z: f32, _out_normal: &mut Vector3) {
        unimplemented!("get_face_normal")
    }
    fn get_lerped_normal(&self, _x: f32, _z: f32, _out_normal: &mut Vector3) {
        unimplemented!("get_lerped_normal")
    }
    fn get_vertex_normal(&self, _x: u32, _z: u32, _out_normal: &mut Vector3) {
        unimplemented!("get_vertex_normal")
    }
    fn get_sea_level(&self) -> f32 {
        self.sea
    }
    fn get_water_level_by_index(&self, _index: i32) -> f32 {
        unimplemented!("get_water_level_by_index")
    }
    fn get_water_level_xz(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("get_water_level_xz")
    }
    fn get_lerped_water_level(&self, _x: f32, _z: f32) -> f32 {
        unimplemented!("get_lerped_water_level")
    }
    fn get_water_depth_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        unimplemented!("get_water_depth_at_vertex")
    }
    fn cell_has_water(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("cell_has_water")
    }
    fn cell_has_land(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("cell_has_land")
    }
    fn is_land_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_land_vertex")
    }
    fn is_water_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_water_vertex")
    }
    fn is_sea_vertex(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_sea_vertex")
    }
    fn are_sea_vertices(&self, _rect: &GridRect<i32>) -> bool {
        unimplemented!("are_sea_vertices")
    }
}
impl TerrainInterface for FakeTerrainInterface {
    fn do_post_city_init(&self) {
        unimplemented!("do_post_city_init")
    }
    fn set_terrain_type(&self, _terrain_type: i32) -> bool {
        unimplemented!("set_terrain_type")
    }
    fn terrain_type(&self) -> i32 {
        unimplemented!("terrain_type")
    }
    fn create_flat_areas(&self, _enabled: bool) {
        unimplemented!("create_flat_areas")
    }
    fn create_shore_cliffs(&self, _enabled: bool) -> bool {
        unimplemented!("create_shore_cliffs")
    }
    fn set_sea_level(&self, _sea_level: f32) -> bool {
        unimplemented!("set_sea_level")
    }
    fn change_sea_level(&self, _a0: bool) -> bool {
        unimplemented!("change_sea_level")
    }
    fn get_default_terrain_raise_lower_amount(&self) -> f32 {
        unimplemented!("get_default_terrain_raise_lower_amount")
    }
    fn change_terrain_level(&self, _a0: bool, _amount: f32) {
        unimplemented!("change_terrain_level")
    }
    fn set_altitude_by_index(&self, _index: i32, _altitude: f32) {
        unimplemented!("set_altitude_by_index")
    }
    fn set_altitude_at_vertex(&self, _x: i32, _z: i32, _altitude: f32) {
        unimplemented!("set_altitude_at_vertex")
    }
    fn set_altitude_rect(&self, _out_rect: &mut GridRect<i32>, _altitude: f32, _lock: bool, _redisplay_flags: u32) {
        unimplemented!("set_altitude_rect")
    }
    fn lock_altitude(&self, _out_rect: &mut GridRect<i32>, _lock: bool) {
        unimplemented!("lock_altitude")
    }
    fn number_of_water_vertices(&self) -> i32 {
        unimplemented!("number_of_water_vertices")
    }
    fn number_of_water_vertices_rect(&self, _rect: &GridRect<i32>) -> i32 {
        unimplemented!("number_of_water_vertices_rect")
    }
    fn get_sediment_value(&self, _slope: f32, _moisture: f32) -> f32 {
        unimplemented!("get_sediment_value")
    }
    fn start_flood(&self) {
        unimplemented!("start_flood")
    }
    fn apply_brush(&self, _brush: u32, _out_brush_parameters: &mut TerrainBrushParameters) -> bool {
        unimplemented!("apply_brush")
    }
    fn get_brush_exemplar_id(&self, _brush_type: TerrainBrushTypes, _out_brush_exemplar_id: &mut u32) -> bool {
        unimplemented!("get_brush_exemplar_id")
    }
    fn begin_brush_scrub(&self, _brush: u32, _flags: u32) {
        unimplemented!("begin_brush_scrub")
    }
    fn end_brush_scrub(&self, _brush: u32, _flags: u32) {
        unimplemented!("end_brush_scrub")
    }
    fn brush_radius(&self, _brush: u32) -> f32 {
        unimplemented!("brush_radius")
    }
    fn get_cost_per_brush_application(&self, _brush: u32) -> i64 {
        unimplemented!("get_cost_per_brush_application")
    }
    fn get_ui_elements_for_brush(
        &self,
        _brush: u32,
        _out_ui_elements_for_brush: &mut TerrainUIElementsForBrush,
    ) -> bool {
        unimplemented!("get_ui_elements_for_brush")
    }
    fn update_wave_producers(&self) {
        unimplemented!("update_wave_producers")
    }
    fn is_good_wave_producer_location(&self, _x: f32, _y: f32, _z: f32) -> bool {
        unimplemented!("is_good_wave_producer_location")
    }
    fn get_view(&self) -> Option<Rc<dyn TerrainViewInterface>> {
        unimplemented!("get_view")
    }
    fn do_lighting(&self, _rect: &GridRect<i32>) {
        unimplemented!("do_lighting")
    }
    fn redisplay_terrain_points(
        &self,
        _redisplay_lighting: bool,
        _redisplay_water: bool,
        _lo: &GridPoint<i32>,
        _hi: &GridPoint<i32>,
        _redisplay_flags: u32,
    ) {
        unimplemented!("redisplay_terrain_points")
    }
    fn redisplay_terrain_rect(
        &self,
        _redisplay_lighting: bool,
        _redisplay_water: bool,
        _rect: &GridRect<i32>,
        _redisplay_flags: u32,
    ) {
        unimplemented!("redisplay_terrain_rect")
    }
    fn is_triangulation_flipped(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_triangulation_flipped")
    }
    fn hide_terrain_cell(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("hide_terrain_cell")
    }
    fn hide_even_triangle(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("hide_even_triangle")
    }
    fn hide_odd_triangle(&self, _x: u32, _z: u32, _hidden: bool) {
        unimplemented!("hide_odd_triangle")
    }
    fn is_even_triangle_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_even_triangle_hidden")
    }
    fn is_odd_triangle_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_odd_triangle_hidden")
    }
    fn is_whole_cell_hidden(&self, _x: u32, _z: u32) -> bool {
        unimplemented!("is_whole_cell_hidden")
    }
    fn is_point_hidden(&self, _x: f32, _z: f32) -> bool {
        unimplemented!("is_point_hidden")
    }
    fn start_accumulating_texture_updates(&self) {
        unimplemented!("start_accumulating_texture_updates")
    }
    fn stop_accumulating_texture_updates(&self) {
        unimplemented!("stop_accumulating_texture_updates")
    }
    fn is_accumulating_texture_updates(&self) -> bool {
        unimplemented!("is_accumulating_texture_updates")
    }
    fn set_terrain_cell_flags(&self, _x: u32, _z: u32, _flags: u32) -> bool {
        unimplemented!("set_terrain_cell_flags")
    }
    fn get_terrain_cell_flags(&self, _x: u32, _z: u32) -> u32 {
        unimplemented!("get_terrain_cell_flags")
    }
    fn get_water_surface_display_state(&self) -> bool {
        unimplemented!("get_water_surface_display_state")
    }
    fn set_water_surface_display_state(&self, _water_surface_display_state: bool) {
        unimplemented!("set_water_surface_display_state")
    }
    fn get_plumbing_info_display_state(&self) -> bool {
        unimplemented!("get_plumbing_info_display_state")
    }
    fn set_plumbing_info_display_state(&self, _plumbing_info_display_state: bool) {
        unimplemented!("set_plumbing_info_display_state")
    }
    fn begin_long_terrain_operation(&self) {
        unimplemented!("begin_long_terrain_operation")
    }
    fn end_long_terrain_operation(&self) {
        unimplemented!("end_long_terrain_operation")
    }
    fn reconcile_edges_with_neighboring_cities(&self, _keep_north: bool, _keep_east: bool, _keep_south: bool) {
        unimplemented!("reconcile_edges_with_neighboring_cities")
    }
    fn save_obliterated(&self, _persist_db_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unimplemented!("save_obliterated")
    }
}

fn dev(alt: f32, sea: f32) -> Rc<LandfillDeveloper> {
    let d = LandfillDeveloper::new();
    *d.city.borrow_mut() = Some(Rc::new(FakeCity));
    *d.terrain.borrow_mut() = Some(Rc::new(FakeTerrainInterface { alt, sea }));
    d
}

fn zone_at(r: [i32; 4], level: f32) -> ZoneRef {
    let mut z = Zone::new();
    z.region = Some(Box::new(CellRegion {
        bounds: GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] },
        unused_10: 0,
        width: 0,
        height: 0,
        row_word_count: 0,
        rows: Vec::new(),
    }));
    z.level_altitude = level;
    Rc::new(crate::landfill_zone::ZoneCell::new(z))
}

/// Returns the first zone whose bounds contain the cell (high sides exclusive), handed out as the av_iface face (the same object), or none if the cell lies outside every zone.
#[test]
fn landfill_zone_from_cell_is_the_face_of_the_first_zone() {
    use av_iface::LandfillZoneInterface;
    let d = dev(2.0, 3.0);
    let a = zone_at([10, 20, 15, 25], 1.0);
    let b = zone_at([12, 22, 40, 40], 2.0);
    d.zones.borrow_mut().push(a.clone());
    d.zones.borrow_mut().push(b.clone());
    let got = LandfillDeveloperInterface::get_landfill_zone_from_cell(&*d, 12, 22).expect("in a and b");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&a)), "the first in the list");
    assert_eq!(got.region_bounds(), Some(GridRect { x1: 10, y1: 20, x2: 15, y2: 25 }));
    // x == x2 of a is outside it: b.
    let got = LandfillDeveloperInterface::get_landfill_zone_from_cell(&*d, 15, 22).expect("in b");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&b)));
    assert!(LandfillDeveloperInterface::get_landfill_zone_from_cell(&*d, 9, 20).is_none());
    assert!(LandfillDeveloperInterface::get_landfill_zone_from_cell(&*d, 40, 39).is_none());
    // A zone without its region reads as no rectangle.
    b.borrow_mut().region = None;
    let face: Rc<LandfillZone> = b.clone();
    assert_eq!(face.region_bounds(), None);
    // The read is a shared borrow: it coexists with another one.
    let _r = a.borrow();
    assert!(LandfillZoneInterface::region_bounds(&*a).is_some());
}
