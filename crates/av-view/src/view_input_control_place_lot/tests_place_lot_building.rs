//! Covers the building half of placing a lot after a successful default construction. A lot with no building, such as a bus stop or park configuration whose building type resolves to 0 so there is nothing to fetch, must not panic. A lot that has a building gets the transient aura 2 at the building's position, plus the pipe and subway checks.

use super::tests_lot_center_and_networks::Fake as CityFake;
use super::*;
use av_iface::prelude::ctx;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::rc::Weak;

#[derive(Default)]
struct L {
    building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
}
impl Object for L {}

/// One object for the building occupant, its `OccupantInterface` and its property holder, as the
/// original's BuildingOccupant is all three.
struct Bld {
    me: Weak<Bld>,
    pos: [f32; 3],
    log: RefCell<Vec<String>>,
}
impl Object for Bld {}

#[derive(Default)]
struct Aura {
    log: RefCell<Vec<String>>,
}
impl Object for Aura {}

#[derive(Default)]
struct Nm {
    log: RefCell<Vec<String>>,
}
impl Object for Nm {}

impl LotInterface for L {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unimplemented!("ISC4Lot::as_property_holder")
    }
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        unimplemented!("ISC4Lot::as_traffic_source")
    }
    fn init(&self) -> bool {
        unimplemented!("ISC4Lot::init")
    }
    fn is_initialized(&self) -> bool {
        unimplemented!("ISC4Lot::is_initialized")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4Lot::shutdown")
    }
    fn post_city_init(&self) {
        unimplemented!("ISC4Lot::post_city_init")
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        unimplemented!("ISC4Lot::get_lot_configuration")
    }
    fn set_lot_configuration(&self, _lot_configuration: Option<&Rc<dyn LotConfigurationInterface>>) {
        unimplemented!("ISC4Lot::set_lot_configuration")
    }
    fn get_lot_configuration_object(
        &self,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<LotConfigObject>> {
        unimplemented!("ISC4Lot::get_lot_configuration_object")
    }
    fn get_flags(&self) -> i32 {
        unimplemented!("ISC4Lot::get_flags")
    }
    fn set_flags(&self, _flags: i32) {
        unimplemented!("ISC4Lot::set_flags")
    }
    fn get_bounding_rect(&self, _out_rect: &mut GridRect<i32>) {
        unimplemented!("ISC4Lot::get_bounding_rect")
    }
    fn get_center(&self, _out_vector: &mut [f32; 3]) {
        unimplemented!("ISC4Lot::get_center")
    }
    fn get_altitude(&self) -> f32 {
        unimplemented!("ISC4Lot::get_altitude")
    }
    fn set_altitude(&self, _altitude: f32) {
        unimplemented!("ISC4Lot::set_altitude")
    }
    fn get_slope(&self) -> f32 {
        unimplemented!("ISC4Lot::get_slope")
    }
    fn get_slope_at_time_of_construction(&self) -> f32 {
        unimplemented!("ISC4Lot::get_slope_at_time_of_construction")
    }
    fn update_slope(&self) {
        unimplemented!("ISC4Lot::update_slope")
    }
    fn get_location(&self, _out_value: &mut i32, _out_value2: &mut i32) {
        unimplemented!("ISC4Lot::get_location")
    }
    fn get_size(&self, _out_value: &mut u8, _out_value2: &mut u8) {
        unimplemented!("ISC4Lot::get_size")
    }
    fn get_facing(&self) -> i32 {
        unimplemented!("ISC4Lot::get_facing")
    }
    fn set_facing(&self, _facing: i32) {
        unimplemented!("ISC4Lot::set_facing")
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        unimplemented!("ISC4Lot::get_unit")
    }
    fn set_unit(&self, _business_unit: Option<&Rc<dyn BusinessUnitInterface>>) {
        unimplemented!("ISC4Lot::set_unit")
    }
    fn has_job_access(&self) -> bool {
        unimplemented!("ISC4Lot::has_job_access")
    }
    fn has_road_access(&self) -> bool {
        unimplemented!("ISC4Lot::has_road_access")
    }
    fn has_organic_road_access(&self, _purpose_type: BuildingOccupant_PurposeType) -> bool {
        unimplemented!("ISC4Lot::has_organic_road_access")
    }
    fn update_road_access(&self) {
        unimplemented!("ISC4Lot::update_road_access")
    }
    fn get_zone_type(&self) -> i32 {
        unimplemented!("ISC4Lot::get_zone_type")
    }
    fn update_zone_type(&self) {
        unimplemented!("ISC4Lot::update_zone_type")
    }
    fn get_state(&self) -> Lot_HabitationState {
        unimplemented!("ISC4Lot::get_state")
    }
    fn set_state(
        &self,
        _habitation_state: Lot_HabitationState,
        _wealth_type: BuildingOccupant_WealthType,
        _vacate_reason: Lot_VacateReason,
    ) {
        unimplemented!("ISC4Lot::set_state")
    }
    fn get_condition(&self) -> Lot_BuildingCondition {
        unimplemented!("ISC4Lot::get_condition")
    }
    fn set_condition(&self, _building_condition: Lot_BuildingCondition) {
        unimplemented!("ISC4Lot::set_condition")
    }
    fn is_in_livable_state(&self) -> bool {
        unimplemented!("ISC4Lot::is_in_livable_state")
    }
    fn has_capacity(&self) -> bool {
        unimplemented!("ISC4Lot::has_capacity")
    }
    fn is_in_demolishable_state(&self) -> bool {
        unimplemented!("ISC4Lot::is_in_demolishable_state")
    }
    fn get_days_since_last_state_change(&self) -> i32 {
        unimplemented!("ISC4Lot::get_days_since_last_state_change")
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        unimplemented!("ISC4Lot::get_occupant_wealth")
    }
    fn get_land_value(&self) -> u64 {
        unimplemented!("ISC4Lot::get_land_value")
    }
    fn is_historical(&self) -> bool {
        unimplemented!("ISC4Lot::is_historical")
    }
    fn set_historical(&self, _historical: bool) {
        unimplemented!("ISC4Lot::set_historical")
    }
    fn get_vacate_reason(&self) -> Lot_VacateReason {
        unimplemented!("ISC4Lot::get_vacate_reason")
    }
    fn get_building_type(&self, _flag: bool) -> i32 {
        unimplemented!("ISC4Lot::get_building_type")
    }
    fn set_building_type(&self, _building_type: u32) {
        unimplemented!("ISC4Lot::set_building_type")
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building.borrow().clone()
    }
    fn get_lot_occupants(&self, _out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        unimplemented!("ISC4Lot::get_lot_occupants")
    }
    fn get_capacity_by_wealth(&self, _wealth_type: BuildingOccupant_WealthType) -> i32 {
        unimplemented!("ISC4Lot::get_capacity_by_wealth")
    }
    fn get_capacity_by_developer_type(
        &self,
        _developer_type: BuildingDevelopmentSimulator_DeveloperType,
        _flag: bool,
    ) -> i32 {
        unimplemented!("ISC4Lot::get_capacity_by_developer_type")
    }
    fn get_available_capacity(&self, _developer_type: BuildingDevelopmentSimulator_DeveloperType, _flag: bool) -> i32 {
        unimplemented!("ISC4Lot::get_available_capacity")
    }
    fn get_population(&self, _developer_type: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unimplemented!("ISC4Lot::get_population")
    }
    fn get_populations(&self) -> Vec<BTreeMap<u32, u16>> {
        unimplemented!("ISC4Lot::get_populations")
    }
    fn set_population(&self, _developer_type: BuildingDevelopmentSimulator_DeveloperType, _population: u16) -> bool {
        unimplemented!("ISC4Lot::set_population")
    }
    fn get_travel_population(&self, _developer_type: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unimplemented!("ISC4Lot::get_travel_population")
    }
    fn reset_travel_population(&self) {
        unimplemented!("ISC4Lot::reset_travel_population")
    }
    fn add_travel_population(&self, _lot: Option<&Rc<dyn LotInterface>>) {
        unimplemented!("ISC4Lot::add_travel_population")
    }
    fn get_travel_designate(&self) -> Option<Rc<dyn LotInterface>> {
        unimplemented!("ISC4Lot::get_travel_designate")
    }
    fn set_travel_designate(&self, _lot: Option<&Rc<dyn LotInterface>>) {
        unimplemented!("ISC4Lot::set_travel_designate")
    }
    fn get_occupancy(&self) -> f32 {
        unimplemented!("ISC4Lot::get_occupancy")
    }
    fn get_occupancy_by_type(&self, _out_b_tree_map: &mut BTreeMap<u32, Percentage>) {
        unimplemented!("ISC4Lot::get_occupancy_by_type")
    }
    fn get_travel_jobs(&self, _wealth_type: BuildingOccupant_WealthType) -> f32 {
        unimplemented!("ISC4Lot::get_travel_jobs")
    }
    fn get_jobs(&self, _out_values: &mut [f32; 4]) -> f32 {
        unimplemented!("ISC4Lot::get_jobs")
    }
    fn get_needs_power(&self) -> bool {
        unimplemented!("ISC4Lot::get_needs_power")
    }
    fn get_has_power(&self) -> bool {
        unimplemented!("ISC4Lot::get_has_power")
    }
    fn set_has_power(&self, _has_power: bool) {
        unimplemented!("ISC4Lot::set_has_power")
    }
    fn get_vertices_are_locked(&self) -> bool {
        unimplemented!("ISC4Lot::get_vertices_are_locked")
    }
    fn set_vertices_are_locked(&self, _vertices_are_locked: bool) {
        unimplemented!("ISC4Lot::set_vertices_are_locked")
    }
}

impl BuildingOccupantInterface for Bld {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me.upgrade().expect("fake building alive")
    }
    fn get_building_type(&self) -> i32 {
        unimplemented!("ISC4BuildingOccupant::get_building_type")
    }
    fn set_building_type(&self, _building_type: u32) {
        unimplemented!("ISC4BuildingOccupant::set_building_type")
    }
    fn get_building_age(&self) -> i32 {
        unimplemented!("ISC4BuildingOccupant::get_building_age")
    }
    fn set_building_age(&self, _building_age: i32) {
        unimplemented!("ISC4BuildingOccupant::set_building_age")
    }
    fn set_bounding_box(&self, _vector: &[f32; 3], _vector2: &[f32; 3]) {
        unimplemented!("ISC4BuildingOccupant::set_bounding_box")
    }
    fn get_completion_percent(&self) -> Percentage {
        unimplemented!("ISC4BuildingOccupant::get_completion_percent")
    }
    fn set_completion_percent(&self, _percentage: &Percentage) {
        unimplemented!("ISC4BuildingOccupant::set_completion_percent")
    }
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        unimplemented!("ISC4BuildingOccupant::get_building_profile")
    }
    fn get_building_name(&self) -> EngineString {
        unimplemented!("ISC4BuildingOccupant::get_building_name")
    }
    fn get_exemplar_name(&self) -> EngineString {
        unimplemented!("ISC4BuildingOccupant::get_exemplar_name")
    }
    fn get_orientation(&self) -> i32 {
        unimplemented!("ISC4BuildingOccupant::get_orientation")
    }
    fn set_orientation(&self, _orientation: i32) -> bool {
        unimplemented!("ISC4BuildingOccupant::set_orientation")
    }
    fn is_lit(&self) -> bool {
        unimplemented!("ISC4BuildingOccupant::is_lit")
    }
    fn set_lit(&self, _lit: bool) {
        unimplemented!("ISC4BuildingOccupant::set_lit")
    }
    fn set_name(&self, _out_string: &mut EngineString) {
        unimplemented!("ISC4BuildingOccupant::set_name")
    }
    fn get_name(&self, _out_string: &mut EngineString) -> bool {
        unimplemented!("ISC4BuildingOccupant::get_name")
    }
}

impl OccupantInterface for Bld {
    fn init(&self) -> bool {
        unimplemented!("ISC4Occupant::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4Occupant::shutdown")
    }
    fn is_initialized(&self) -> bool {
        unimplemented!("ISC4Occupant::is_initialized")
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        let me: Rc<dyn PropertyHolderInterface> = self.me.upgrade().expect("fake building alive");
        Some(me)
    }
    fn get_type(&self) -> u32 {
        unimplemented!("ISC4Occupant::get_type")
    }
    fn get_position(&self, _out_vector: &mut [f32; 3]) {
        *_out_vector = self.pos;
    }
    fn set_position(&self, _vector: &[f32; 3]) {
        unimplemented!("ISC4Occupant::set_position")
    }
    fn get_bounding_box(&self, _out_vector: &mut [f32; 3], _out_vector2: &mut [f32; 3]) {
        unimplemented!("ISC4Occupant::get_bounding_box")
    }
    fn get_bounding_city_cells(&self, _out_rect: &mut GridRect<i32>) {
        unimplemented!("ISC4Occupant::get_bounding_city_cells")
    }
    fn set_removal_flags(&self, _removal_flags: i32) {
        unimplemented!("ISC4Occupant::set_removal_flags")
    }
    fn unset_removal_flags(&self, _value: i32) {
        unimplemented!("ISC4Occupant::unset_removal_flags")
    }
    fn can_remove(&self, _remove: i32) -> bool {
        unimplemented!("ISC4Occupant::can_remove")
    }
    fn post_occupant_message(&self, _value: u32, _value2: u32) {
        unimplemented!("ISC4Occupant::post_occupant_message")
    }
    fn get_highlight(&self) -> i32 {
        unimplemented!("ISC4Occupant::get_highlight")
    }
    fn set_highlight(&self, _value: i32, _flag: bool) {
        unimplemented!("ISC4Occupant::set_highlight")
    }
    fn set_visibility(&self, _flag: bool, _flag2: bool) {
        unimplemented!("ISC4Occupant::set_visibility")
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unimplemented!("ISC4Occupant::get_placeable_object")
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unimplemented!("ISC4Occupant::get_or_create_placeable_object")
    }
    fn set_placeable_object(&self, _sc43_d_placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        unimplemented!("ISC4Occupant::set_placeable_object")
    }
    fn is_occupant_group(&self, _occupant_group: u32) -> bool {
        unimplemented!("ISC4Occupant::is_occupant_group")
    }
    fn add_occupant_group(&self, _value: u32) {
        unimplemented!("ISC4Occupant::add_occupant_group")
    }
    fn get_occupant_groups(&self, _out_values: &mut BTreeSet<u32>) -> bool {
        unimplemented!("ISC4Occupant::get_occupant_groups")
    }
    fn get_occupant_manager_b_box(&self, _out_values: &mut [u8; 4]) -> bool {
        unimplemented!("ISC4Occupant::get_occupant_manager_b_box")
    }
    fn set_occupant_manager_b_box(&self, _values: &[u8; 4]) {
        unimplemented!("ISC4Occupant::set_occupant_manager_b_box")
    }
    fn get_lot_tag(&self, _out_lot_tag: &mut u32) -> bool {
        unimplemented!("ISC4Occupant::get_lot_tag")
    }
    fn set_lot_tag(&self, _lot_tag: u32) {
        unimplemented!("ISC4Occupant::set_lot_tag")
    }
    fn set_flag(&self, _flag: u32) {
        unimplemented!("ISC4Occupant::set_flag")
    }
    fn set_all_flags(&self, _all_flags: u32) {
        unimplemented!("ISC4Occupant::set_all_flags")
    }
    fn clear_flag(&self, _value: u32) {
        unimplemented!("ISC4Occupant::clear_flag")
    }
    fn is_flag_set(&self, _flag_set: u32) -> bool {
        unimplemented!("ISC4Occupant::is_flag_set")
    }
    fn get_flags(&self) -> u32 {
        unimplemented!("ISC4Occupant::get_flags")
    }
}

impl PropertyHolderInterface for Bld {
    fn has_property(&self, _id: u32) -> bool {
        unimplemented!("ISCPropertyHolder::has_property")
    }
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        unimplemented!("ISCPropertyHolder::get_property_list")
    }
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.log.borrow_mut().push(format!("get_property {id:#x}"));
        None
    }
    fn get_property_u32(&self, _id: u32, _out_property_u32: &mut u32) -> bool {
        unimplemented!("ISCPropertyHolder::get_property_u32")
    }
    fn get_property_string(&self, _id: u32, _out_string: &mut EngineString) -> bool {
        unimplemented!("ISCPropertyHolder::get_property_string")
    }
    fn get_property_ref(&self, _id: u32, _iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        unimplemented!("ISCPropertyHolder::get_property_ref")
    }
    fn get_property_data(&self, _id: u32, _buffer: *mut c_void, _size: &mut u32) -> bool {
        unimplemented!("ISCPropertyHolder::get_property_data")
    }
    fn add_property(&self, _property: Option<&Rc<dyn PropertyInterface>>, _notify: bool) {
        unimplemented!("ISCPropertyHolder::add_property")
    }
    fn add_property_variant(&self, _id: u32, _variant: Option<&Rc<dyn VariantInterface>>, _notify: bool) {
        unimplemented!("ISCPropertyHolder::add_property_variant")
    }
    fn add_property_u32(&self, _value: u32, _value2: u32, _flag: bool) {
        unimplemented!("ISCPropertyHolder::add_property_u32")
    }
    fn add_property_string(&self, _value: u32, _string: &EngineString, _flag: bool) {
        unimplemented!("ISCPropertyHolder::add_property_string")
    }
    fn add_property_unknown(&self, _value: u32, _unknown: Option<&Rc<dyn Object>>, _flag: bool) {
        unimplemented!("ISCPropertyHolder::add_property_unknown")
    }
    fn add_property_data(&self, _value: u32, _out_value: *mut c_void, _value2: u32, _flag: bool) {
        unimplemented!("ISCPropertyHolder::add_property_data")
    }
    fn copy_add_property(&self, _property: Option<&Rc<dyn PropertyInterface>>, _notify: bool) {
        unimplemented!("ISCPropertyHolder::copy_add_property")
    }
    fn remove_property(&self, _id: u32, _notify: bool) -> bool {
        unimplemented!("ISCPropertyHolder::remove_property")
    }
    fn remove_all_properties(&self, _notify: bool) {
        unimplemented!("ISCPropertyHolder::remove_all_properties")
    }
    fn enum_properties(&self, _enum_fn: PropertyHolder_EnumFn, _out_value: *mut c_void) {
        unimplemented!("ISCPropertyHolder::enum_properties")
    }
    fn enum_properties_filtered(
        &self,
        _enum_filter_fn: PropertyHolder_EnumFilterFn,
        _enum_fn: PropertyHolder_EnumFn,
        _out_value: *mut c_void,
    ) {
        unimplemented!("ISCPropertyHolder::enum_properties_filtered")
    }
    fn compact_properties(&self) {
        unimplemented!("ISCPropertyHolder::compact_properties")
    }
}

impl AuraSimulatorInterface for Aura {
    fn init(&self) -> bool {
        unimplemented!("ISC4AuraSimulator::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4AuraSimulator::shutdown")
    }
    fn get_aura_value(&self, _value: i32, _value2: i32) -> i8 {
        unimplemented!("ISC4AuraSimulator::get_aura_value")
    }
    fn add_transient_effect(&self, _value: f32, _value2: f32, _value3: f32, _value4: f32) {
        unimplemented!("ISC4AuraSimulator::add_transient_effect")
    }
    fn add_transient_effect_kind(&self, x: f32, z: f32, transient_aura_effect: AuraSimulator_TransientAuraEffect) {
        self.log.borrow_mut().push(format!("aura {x} {z} {}", transient_aura_effect.0));
    }
    fn get_mayor_rating(&self) -> i32 {
        unimplemented!("ISC4AuraSimulator::get_mayor_rating")
    }
    fn get_max_mayor_rating(&self, _out_point: &mut GridPoint<i32>) -> i32 {
        unimplemented!("ISC4AuraSimulator::get_max_mayor_rating")
    }
    fn get_min_mayor_rating(&self, _out_point: &mut GridPoint<i32>) -> i32 {
        unimplemented!("ISC4AuraSimulator::get_min_mayor_rating")
    }
    fn bust_strike(&self, _strike_buster: AuraSimulator_eStrikeBuster) {
        unimplemented!("ISC4AuraSimulator::bust_strike")
    }
    fn get_aura_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        unimplemented!("ISC4AuraSimulator::get_aura_grid")
    }
    fn get_transient_aura_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        unimplemented!("ISC4AuraSimulator::get_transient_aura_grid")
    }
    fn get_park_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        unimplemented!("ISC4AuraSimulator::get_park_map")
    }
    fn get_landmark_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        unimplemented!("ISC4AuraSimulator::get_landmark_map")
    }
}

impl NetworkManagerInterface for Nm {
    fn init(&self) -> bool {
        unimplemented!("ISC4NetworkManager::init")
    }
    fn shutdown(&self) -> bool {
        unimplemented!("ISC4NetworkManager::shutdown")
    }
    fn get_network_tool(&self, _network_type: NetworkManager_eNetworkType, _flag: bool) -> Option<Rc<NetworkTool>> {
        unimplemented!("ISC4NetworkManager::get_network_tool")
    }
    fn destroy_network_occupants(&self, _values: &[Rc<dyn OccupantInterface>]) {
        unimplemented!("ISC4NetworkManager::destroy_network_occupants")
    }
    fn queue_removals(&self, _flag: bool) {
        unimplemented!("ISC4NetworkManager::queue_removals")
    }
    fn remove_or_replace_occupant(
        &self,
        _tool: &NetworkTool,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        _replaced: &mut bool,
    ) -> bool {
        unimplemented!("ISC4NetworkManager::remove_or_replace_occupant")
    }
    fn is_occupant_subway_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let o = occupant.expect("the building's occupant");
        self.log.borrow_mut().push(format!("subway? {:?}", Rc::as_ptr(o).cast::<u8>()));
        false
    }
    fn find_pipe_occupant(&self, _value: i32, _value2: i32) -> Option<Rc<PipeOccupant>> {
        unimplemented!("ISC4NetworkManager::find_pipe_occupant")
    }
    fn find_pipe_connection_occupant(&self, _value: i32, _value2: i32) -> Option<Rc<PipeConnectionOccupant>> {
        unimplemented!("ISC4NetworkManager::find_pipe_connection_occupant")
    }
    fn get_all_intersection_pieces(
        &self,
        _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        _out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        _occupant_manager: Option<&Rc<dyn OccupantManagerInterface>>,
        _network_occupant2: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        unimplemented!("ISC4NetworkManager::get_all_intersection_pieces")
    }
    fn map_preview_texture(&self, _value: u32, _out_value: &mut u8) -> u32 {
        unimplemented!("ISC4NetworkManager::map_preview_texture")
    }
    fn map_shadow_texture(&self, _value: u32, _out_value: &mut u8, _value2: u32, _value3: u32) -> u32 {
        unimplemented!("ISC4NetworkManager::map_shadow_texture")
    }
    fn map_path(&self, _value: u32) -> u32 {
        unimplemented!("ISC4NetworkManager::map_path")
    }
    fn register_construction_crew(&self, _network_construction_crew: Option<&Rc<NetworkConstructionCrew>>) {
        unimplemented!("ISC4NetworkManager::register_construction_crew")
    }
    fn unregister_construction_crew(&self, _network_construction_crew: Option<&Rc<NetworkConstructionCrew>>) {
        unimplemented!("ISC4NetworkManager::unregister_construction_crew")
    }
    fn get_water_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
        unimplemented!("ISC4NetworkManager::get_water_occupant_filter")
    }
    fn get_subway_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
        unimplemented!("ISC4NetworkManager::get_subway_occupant_filter")
    }
    fn create_connection_node(
        &self,
        _out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        _network_type: NetworkManager_eNetworkType,
        _point: &GridPoint<i32>,
        _value: u32,
        _value2: u32,
        _value3: u32,
        _value4: u8,
    ) -> bool {
        unimplemented!("ISC4NetworkManager::create_connection_node")
    }
    fn autoconnect_lot_nodes(&self, _lot: Option<&Rc<dyn LotInterface>>, _values: &[Rc<dyn OccupantInterface>]) {
        unimplemented!("ISC4NetworkManager::autoconnect_lot_nodes")
    }
    fn get_english_network_name(&self, _network_type: NetworkManager_eNetworkType) -> &'static str {
        unimplemented!("ISC4NetworkManager::get_english_network_name")
    }
    fn add_to_retrofit_list(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        unimplemented!("ISC4NetworkManager::add_to_retrofit_list")
    }
    fn read(&self, _istream: &dyn IStream) -> bool {
        unimplemented!("ISC4NetworkManager::read")
    }
    fn write(&self, _ostream: &dyn OStream) -> bool {
        unimplemented!("ISC4NetworkManager::write")
    }
    fn get_gzclsid(&self) -> i32 {
        unimplemented!("ISC4NetworkManager::get_gzclsid")
    }
    fn do_message(&self, _message2: Option<&Rc<dyn Message2>>) -> bool {
        unimplemented!("ISC4NetworkManager::do_message")
    }
}

fn control() -> ViewInputControlPlaceLot {
    ViewInputControlPlaceLot::new(0, 0x0500_0001, 0, false)
}

const RECT: GridRect<i32> = GridRect { x1: 10, y1: 12, x2: 10, y2: 12 };

/// A bus stop or park lot whose default construction succeeded but has no building returns early, without touching the aura simulator or the network manager. Neither is installed in this test, so any use would panic. Without this guard, the null building would be dereferenced.
#[test]
fn lot_without_building_does_not_panic() {
    ctx().set_aura_sim(None);
    ctx().set_city(None);
    let lot: Rc<dyn LotInterface> = Rc::new(L::default());
    assert!(!control().finish_placed_lot_building(&lot, &RECT, 270.0));
}

/// A lot with a building (police kiosk, power plant, ...): the transient aura 2
/// goes at the building's x/z, the pipe connection property 0x88ed3303 is looked up on the
/// building, and `IsOccupantSubwayStation` is asked about the building's occupant; with neither,
/// no connection occupant is added.
#[test]
fn lot_with_building_gets_aura_and_connection_checks() {
    let bld = Rc::new_cyclic(|me| Bld { me: me.clone(), pos: [168.0, 270.0, 200.0], log: RefCell::default() });
    let lot = Rc::new(L::default());
    *lot.building.borrow_mut() = Some(bld.clone());
    let lot: Rc<dyn LotInterface> = lot;
    let aura = Rc::new(Aura::default());
    let nm = Rc::new(Nm::default());
    let city = Rc::new(CityFake::default());
    *city.nm.borrow_mut() = Some(nm.clone());
    ctx().set_aura_sim(Some(aura.clone()));
    ctx().set_city(Some(city.clone()));
    let placed = control().finish_placed_lot_building(&lot, &RECT, 270.0);
    ctx().set_aura_sim(None);
    ctx().set_city(None);
    assert!(placed);
    assert_eq!(*aura.log.borrow(), vec!["aura 168 200 2".to_string()]);
    assert_eq!(*bld.log.borrow(), vec![format!("get_property {PIPE_CONNECTION_PROPERTY:#x}")]);
    assert_eq!(*nm.log.borrow(), vec![format!("subway? {:?}", Rc::as_ptr(&bld).cast::<u8>())]);
}

/// Several ploppable kinds in a row, some without a building (bus stop, park, plaza) and some with
/// one (police, power plant, water tower): none panics and each building gets its own aura.
#[test]
fn mixed_ploppables_in_a_row() {
    let aura = Rc::new(Aura::default());
    let city = Rc::new(CityFake::default());
    *city.nm.borrow_mut() = Some(Rc::new(Nm::default()));
    ctx().set_aura_sim(Some(aura.clone()));
    ctx().set_city(Some(city.clone()));
    let c = control();
    let kinds: [(&str, Option<f32>); 6] = [
        ("bus stop", None),
        ("police kiosk", Some(16.0)),
        ("park", None),
        ("coal power", Some(48.0)),
        ("plaza", None),
        ("water tower", Some(80.0)),
    ];
    let mut placed = Vec::new();
    for (name, x) in kinds {
        let lot = Rc::new(L::default());
        if let Some(x) = x {
            let b = Rc::new_cyclic(|me| Bld { me: me.clone(), pos: [x, 0.0, 8.0], log: RefCell::default() });
            *lot.building.borrow_mut() = Some(b);
        }
        let lot: Rc<dyn LotInterface> = lot;
        placed.push((name, c.finish_placed_lot_building(&lot, &RECT, 0.0)));
    }
    ctx().set_aura_sim(None);
    ctx().set_city(None);
    assert_eq!(
        placed,
        vec![
            ("bus stop", false),
            ("police kiosk", true),
            ("park", false),
            ("coal power", true),
            ("plaza", false),
            ("water tower", true)
        ]
    );
    assert_eq!(*aura.log.borrow(), vec!["aura 16 8 2", "aura 48 8 2", "aura 80 8 2"]);
}
