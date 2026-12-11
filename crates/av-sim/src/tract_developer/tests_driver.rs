//! Checks the functions that make virtual calls against fake COM objects, which log each call as "label.method args" for comparison.
//! `UpdatePopulation`: covers the random draws and the floating-point path. Many cases are skipped by capacity, wealth, or zero capacity. Desirability values 100, 150, -30, 32767 and 1 are exercised.
//! Decline: covers state 3, days >= 60 (unsigned), no building, purpose and wealth, and tract shifts 0..3. The seed is set before the walk, and `RandomIterator::Reset` draws `rand()`.
//! Also covers `ListExistingLots`.
//! `IsLotConfigurationSuitable`: covers outcomes 0, 7, 8, 9, 11, 13, 14 and 27, and the counters in record slot 7.
//! `TestForCornerLot`: covers facings 0..3 across all 16 road masks and 3 side patterns.
//! `FindExistingCapacity`: covers kinds 1..5, done.
//! Write and Read: cover versions 1..4 and a short stream.
//! Kind 3 walks the set in address order, so its output is compared sorted.
use super::*;
use framework::libcxx::UnorderedSet;
use std::collections::VecDeque;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static NAMES: RefCell<Vec<(usize, String)>> = const { RefCell::new(Vec::new()) };
}

fn lg(s: impl AsRef<str>) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        l.push_str(s.as_ref());
        l.push('\n');
    });
}

fn name_of<T: ?Sized>(p: &Rc<T>) -> String {
    let a = Rc::as_ptr(p).cast::<u8>() as usize;
    NAMES.with(|n| n.borrow().iter().rev().find(|e| e.0 == a).map_or_else(|| "?".into(), |e| e.1.clone()))
}

#[derive(Default)]
struct Fk {
    name: String,
    sub: i32,
    purpose: i32,
    wealth: i32,
    shift: i32,
    value: i32,
    grid: Option<Rc<Fk>>,
    state: i32,
    days: i32,
    bt: i32,
    lwealth: i32,
    cap: i32,
    hascap: bool,
    avail: i32,
    cfg: Option<Rc<Fk>>,
    stage: i32,
    minc: i32,
    maxc: i32,
    purpose_ok: bool,
    wealth_ok: bool,
    bco: bool,
    roads: Cell<u32>,
    styles: Vec<u32>,
    q: RefCell<VecDeque<u32>>,
    error: bool,
    cells: RefCell<Vec<(i32, i32, Rc<Fk>)>>,
    rect: RefCell<Vec<Rc<Fk>>>,
}

fn mk(f: Fk) -> Rc<Fk> {
    let r = Rc::new(f);
    NAMES.with(|n| n.borrow_mut().push((Rc::as_ptr(&r).cast::<u8>() as usize, r.name.clone())));
    r
}

fn named(name: &str) -> Rc<Fk> {
    mk(Fk { name: name.into(), ..Default::default() })
}

impl Object for Fk {}

impl GrowthDeveloperInterface for Fk {
    fn init(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        unreachable!("ISC4GrowthDeveloper.init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper.shutdown")
    }
    fn get_type(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_type")
    }
    fn get_sub_type(&self) -> i32 {
        lg(format!("{}.get_sub_type", self.name));
        self.sub
    }
    fn get_purpose(&self) -> i32 {
        lg(format!("{}.get_purpose", self.name));
        self.purpose
    }
    fn get_wealth(&self) -> i32 {
        lg(format!("{}.get_wealth", self.name));
        self.wealth
    }
    fn get_construction_info(&self, _a0: &mut BuildingDevelopmentSimulator_ConstructionProfile) {
        unreachable!("ISC4GrowthDeveloper.get_construction_info")
    }
    fn growth_and_decline_lists_are_valid(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper.growth_and_decline_lists_are_valid")
    }
    fn get_growth_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        unreachable!("ISC4GrowthDeveloper.get_growth_list")
    }
    fn get_decline_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        unreachable!("ISC4GrowthDeveloper.get_decline_list")
    }
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        lg(format!("{}.get_desirability_map", self.name));
        self.grid.clone().map(|g| g as Rc<dyn SimGridInterface<i16>>)
    }
    fn get_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unreachable!("ISC4GrowthDeveloper.get_capacity_map")
    }
    fn get_population_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        unreachable!("ISC4GrowthDeveloper.get_population_map")
    }
    fn get_max_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unreachable!("ISC4GrowthDeveloper.get_max_capacity_map")
    }
    fn get_total_capacity(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_total_capacity")
    }
    fn get_source_demand(&self) -> Option<Rc<dyn DemandInterface>> {
        unreachable!("ISC4GrowthDeveloper.get_source_demand")
    }
    fn get_power_supply_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_power_supply_cap")
    }
    fn get_water_supply_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_water_supply_cap")
    }
    fn get_fire_coverage_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_fire_coverage_cap")
    }
    fn get_park_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_park_cap")
    }
    fn get_desirability_threshold(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_desirability_threshold")
    }
    fn get_abandonment_threshold(&self, _a0: BuildingOccupant_DensityType) -> f32 {
        unreachable!("ISC4GrowthDeveloper.get_abandonment_threshold")
    }
    fn get_monopoly_use(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_monopoly_use")
    }
    fn get_style_percentages(&self) -> BTreeMap<u32, Percentage> {
        unreachable!("ISC4GrowthDeveloper.get_style_percentages")
    }
    fn start_map_update(&self) {
        unreachable!("ISC4GrowthDeveloper.start_map_update")
    }
    fn is_map_update_finished(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper.is_map_update_finished")
    }
    fn estimate_desirability(&self, _a0: i32, _a1: i32) -> i32 {
        unreachable!("ISC4GrowthDeveloper.estimate_desirability")
    }
    fn get_subjective_thresholds(&self, _a0: i32, _a1: &mut i32, _a2: &mut i32) {
        unreachable!("ISC4GrowthDeveloper.get_subjective_thresholds")
    }
    fn do_message(&self, _a0: Option<&Rc<dyn Message2>>) -> bool {
        unreachable!("ISC4GrowthDeveloper.do_message")
    }
    fn write(&self, _a0: &dyn OStream) -> bool {
        unreachable!("ISC4GrowthDeveloper.write")
    }
    fn read(&self, _a0: &dyn IStream) -> bool {
        unreachable!("ISC4GrowthDeveloper.read")
    }
    fn get_gzclsid(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper.get_gzclsid")
    }
}
impl SimGridInterface<i16> for Fk {
    fn init(&self) -> bool {
        unreachable!("ISC4SimGrid.init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4SimGrid.shutdown")
    }
    fn get_instance_id(&self) -> u32 {
        unreachable!("ISC4SimGrid.get_instance_id")
    }
    fn set_instance_id(&self, _a0: u32) {
        unreachable!("ISC4SimGrid.set_instance_id")
    }
    fn get_cell_value(&self, _a0: i32, _a1: i32) -> i16 {
        unreachable!("ISC4SimGrid.get_cell_value")
    }
    fn get_average_value_in_cell_rect(&self, _a0: i32, _a1: i32, _a2: i32, _a3: i32) -> i16 {
        unreachable!("ISC4SimGrid.get_average_value_in_cell_rect")
    }
    fn set_tract_size(&self, _a0: i32) {
        unreachable!("ISC4SimGrid.set_tract_size")
    }
    fn get_tract_size(&self) -> i32 {
        unreachable!("ISC4SimGrid.get_tract_size")
    }
    fn get_tract_shift(&self) -> i32 {
        lg(format!("{}.get_tract_shift", self.name));
        self.shift
    }
    fn get_tract_count_x(&self) -> i32 {
        unreachable!("ISC4SimGrid.get_tract_count_x")
    }
    fn get_tract_count_z(&self) -> i32 {
        unreachable!("ISC4SimGrid.get_tract_count_z")
    }
    fn get_tract_width_x(&self) -> f32 {
        unreachable!("ISC4SimGrid.get_tract_width_x")
    }
    fn get_tract_width_z(&self) -> f32 {
        unreachable!("ISC4SimGrid.get_tract_width_z")
    }
    fn get_one_over_tract_width_x(&self) -> f32 {
        unreachable!("ISC4SimGrid.get_one_over_tract_width_x")
    }
    fn get_one_over_tract_width_z(&self) -> f32 {
        unreachable!("ISC4SimGrid.get_one_over_tract_width_z")
    }
    fn tract_is_in_bounds(&self, _a0: i32, _a1: i32) -> bool {
        unreachable!("ISC4SimGrid.tract_is_in_bounds")
    }
    fn position_to_tract(&self, _a0: f32, _a1: f32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("ISC4SimGrid.position_to_tract")
    }
    fn tract_corner_to_position(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("ISC4SimGrid.tract_corner_to_position")
    }
    fn tract_center_to_position(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("ISC4SimGrid.tract_center_to_position")
    }
    fn get_tract_value(&self, x: i32, z: i32) -> i16 {
        lg(format!("{}.get_tract_value {x} {z}", self.name));
        self.value.trunc::<i16>()
    }
    fn get_average_value_in_tract_rect(&self, _a0: i32, _a1: i32, _a2: i32, _a3: i32) -> i16 {
        unreachable!("ISC4SimGrid.get_average_value_in_tract_rect")
    }
    fn get_grid_data(&self) -> std::cell::Ref<'_, [Vec<std::cell::Cell<i16>>]> {
        unreachable!("ISC4SimGrid.get_grid_data")
    }
    fn assign_grid_data(&self, _: &dyn SimGridInterface<i16>) {
        unreachable!("ISC4SimGrid.assign_grid_data")
    }
    fn set_tract_value(&self, _a0: i32, _a1: i32, _a2: i16) {
        unreachable!("ISC4SimGrid.set_tract_value")
    }
    fn set_tract_values(&self, _a0: i16) {
        unreachable!("ISC4SimGrid.set_tract_values")
    }
}
impl LotManager for Fk {
    fn init(&self) -> bool {
        unreachable!("ISC4LotManager.init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4LotManager.shutdown")
    }
    fn get_lot(&self, x: i32, z: i32, include_neighbors: bool) -> Option<Rc<dyn LotInterface>> {
        lg(format!("{}.get_lot {x} {z} {}", self.name, u8::from(include_neighbors)));
        self.cells.borrow().iter().rev().find(|c| c.0 == x && c.1 == z).map(|c| c.2.clone() as Rc<dyn LotInterface>)
    }
    fn get_lot_by_position(&self, _a0: &Vector3) -> Option<Rc<dyn LotInterface>> {
        unreachable!("ISC4LotManager.get_lot_by_position")
    }
    fn get_lots_in_cell_rect(
        &self,
        out_lots: &mut Vec<Rc<dyn LotInterface>>,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        include_neighbors: bool,
    ) {
        lg(format!("{}.get_lots_in_cell_rect {x1} {z1} {x2} {z2} {}", self.name, u8::from(include_neighbors)));
        for l in self.rect.borrow().iter() {
            out_lots.push(l.clone() as Rc<dyn LotInterface>);
        }
    }
    fn get_lots_surrounding_lot(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: &mut Vec<Rc<dyn LotInterface>>,
        _a2: i32,
    ) {
        unreachable!("ISC4LotManager.get_lots_surrounding_lot")
    }
    fn get_lots_surrounding_lot_at_cell(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: &mut Vec<Rc<dyn LotInterface>>,
        _a3: i32,
    ) -> bool {
        unreachable!("ISC4LotManager.get_lots_surrounding_lot_at_cell")
    }
    fn get_lots_surrounding_rect(&self, _a0: &GridRect<i32>, _a1: &mut Vec<Rc<dyn LotInterface>>, _a2: i32) {
        unreachable!("ISC4LotManager.get_lots_surrounding_rect")
    }
    fn get_vertices_at_edge_of_lot(&self, _a0: &GridRect<i32>, _a1: i32, _a2: &mut GridRect<i32>) {
        unreachable!("ISC4LotManager.get_vertices_at_edge_of_lot")
    }
    fn get_neighbor_cells_at_edge_of_lot(&self, _a0: &GridRect<i32>, _a1: i32, _a2: &mut GridRect<i32>) -> bool {
        unreachable!("ISC4LotManager.get_neighbor_cells_at_edge_of_lot")
    }
    fn get_random_lot(&self) -> Option<Rc<dyn LotInterface>> {
        unreachable!("ISC4LotManager.get_random_lot")
    }
    fn get_occupant_lot(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        unreachable!("ISC4LotManager.get_occupant_lot")
    }
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        unreachable!("ISC4LotManager.get_safe_lot_iterator")
    }
    fn get_lot_count(&self) -> i32 {
        unreachable!("ISC4LotManager.get_lot_count")
    }
    fn get_lot_savvy_terrain_vertex_altitude(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: Option<&Rc<dyn LotInterface>>,
        _a3: Option<&mut bool>,
    ) -> f32 {
        unreachable!("ISC4LotManager.get_lot_savvy_terrain_vertex_altitude")
    }
    fn get_lot_savvy_terrain_altitude(&self, _a0: f32, _a1: f32, _a2: Option<&mut bool>) -> f32 {
        unreachable!("ISC4LotManager.get_lot_savvy_terrain_altitude")
    }
    fn get_lot_savvy_cell_altitude(&self, _a0: i32, _a1: i32, _a2: Option<&mut bool>) -> f32 {
        unreachable!("ISC4LotManager.get_lot_savvy_cell_altitude")
    }
    fn can_create_lot(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: i32,
        _a3: i32,
        _a4: bool,
        _a5: bool,
        _a6: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        unreachable!("ISC4LotManager.can_create_lot")
    }
    fn can_create_plopped_lot(
        &self,
        _a0: GridRect<i32>,
        _a1: i32,
        _a2: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        unreachable!("ISC4LotManager.can_create_plopped_lot")
    }
    fn create_lot_if_possible(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: i32,
        _a3: i32,
        _a4: i32,
        _a5: &mut Option<Rc<dyn LotInterface>>,
        _a6: bool,
        _a7: bool,
        _a8: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        unreachable!("ISC4LotManager.create_lot_if_possible")
    }
    fn create_lot(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: i32,
        _a3: i32,
        _a4: i32,
        _a5: &mut Option<Rc<dyn LotInterface>>,
    ) -> bool {
        unreachable!("ISC4LotManager.create_lot")
    }
    fn delete_lot(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotManager.delete_lot")
    }
    fn delete_lots(&self, _a0: i32, _a1: i32, _a2: i32, _a3: i32) {
        unreachable!("ISC4LotManager.delete_lots")
    }
    fn get_lot_vertex_altitude_adjustment_range(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("ISC4LotManager.get_lot_vertex_altitude_adjustment_range")
    }
    fn get_maximum_capacity_grid(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unreachable!("ISC4LotManager.get_maximum_capacity_grid")
    }
}
impl LotInterface for Fk {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unreachable!("ISC4Lot.as_property_holder")
    }
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        unreachable!("ISC4Lot.as_traffic_source")
    }
    fn init(&self) -> bool {
        unreachable!("ISC4Lot.init")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("ISC4Lot.is_initialized")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4Lot.shutdown")
    }
    fn post_city_init(&self) {
        unreachable!("ISC4Lot.post_city_init")
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        lg(format!("{}.get_lot_configuration", self.name));
        self.cfg.clone().map(|c| c as Rc<dyn LotConfigurationInterface>)
    }
    fn set_lot_configuration(&self, _a0: Option<&Rc<dyn LotConfigurationInterface>>) {
        unreachable!("ISC4Lot.set_lot_configuration")
    }
    fn get_lot_configuration_object(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<LotConfigObject>> {
        unreachable!("ISC4Lot.get_lot_configuration_object")
    }
    fn get_flags(&self) -> i32 {
        unreachable!("ISC4Lot.get_flags")
    }
    fn set_flags(&self, _a0: i32) {
        unreachable!("ISC4Lot.set_flags")
    }
    fn get_bounding_rect(&self, _a0: &mut GridRect<i32>) {
        unreachable!("ISC4Lot.get_bounding_rect")
    }
    fn get_center(&self, _a0: &mut [f32; 3]) {
        unreachable!("ISC4Lot.get_center")
    }
    fn get_altitude(&self) -> f32 {
        unreachable!("ISC4Lot.get_altitude")
    }
    fn set_altitude(&self, _a0: f32) {
        unreachable!("ISC4Lot.set_altitude")
    }
    fn get_slope(&self) -> f32 {
        unreachable!("ISC4Lot.get_slope")
    }
    fn get_slope_at_time_of_construction(&self) -> f32 {
        unreachable!("ISC4Lot.get_slope_at_time_of_construction")
    }
    fn update_slope(&self) {
        unreachable!("ISC4Lot.update_slope")
    }
    fn get_location(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("ISC4Lot.get_location")
    }
    fn get_size(&self, _a0: &mut u8, _a1: &mut u8) {
        unreachable!("ISC4Lot.get_size")
    }
    fn get_facing(&self) -> i32 {
        unreachable!("ISC4Lot.get_facing")
    }
    fn set_facing(&self, _a0: i32) {
        unreachable!("ISC4Lot.set_facing")
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        unreachable!("ISC4Lot.get_unit")
    }
    fn set_unit(&self, _a0: Option<&Rc<dyn BusinessUnitInterface>>) {
        unreachable!("ISC4Lot.set_unit")
    }
    fn has_job_access(&self) -> bool {
        unreachable!("ISC4Lot.has_job_access")
    }
    fn has_road_access(&self) -> bool {
        unreachable!("ISC4Lot.has_road_access")
    }
    fn has_organic_road_access(&self, _a0: BuildingOccupant_PurposeType) -> bool {
        unreachable!("ISC4Lot.has_organic_road_access")
    }
    fn update_road_access(&self) {
        unreachable!("ISC4Lot.update_road_access")
    }
    fn get_zone_type(&self) -> i32 {
        unreachable!("ISC4Lot.get_zone_type")
    }
    fn update_zone_type(&self) {
        unreachable!("ISC4Lot.update_zone_type")
    }
    fn get_state(&self) -> Lot_HabitationState {
        lg(format!("{}.get_state", self.name));
        Lot_HabitationState(self.state.cast_unsigned())
    }
    fn set_state(&self, _a0: Lot_HabitationState, _a1: BuildingOccupant_WealthType, _a2: Lot_VacateReason) {
        unreachable!("ISC4Lot.set_state")
    }
    fn get_condition(&self) -> Lot_BuildingCondition {
        unreachable!("ISC4Lot.get_condition")
    }
    fn set_condition(&self, _a0: Lot_BuildingCondition) {
        unreachable!("ISC4Lot.set_condition")
    }
    fn is_in_livable_state(&self) -> bool {
        unreachable!("ISC4Lot.is_in_livable_state")
    }
    fn has_capacity(&self) -> bool {
        lg(format!("{}.has_capacity", self.name));
        self.hascap
    }
    fn is_in_demolishable_state(&self) -> bool {
        unreachable!("ISC4Lot.is_in_demolishable_state")
    }
    fn get_days_since_last_state_change(&self) -> i32 {
        lg(format!("{}.get_days_since_last_state_change", self.name));
        self.days
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        lg(format!("{}.get_occupant_wealth", self.name));
        BuildingOccupant_WealthType(self.lwealth.cast_unsigned())
    }
    fn get_land_value(&self) -> u64 {
        unreachable!("ISC4Lot.get_land_value")
    }
    fn is_historical(&self) -> bool {
        unreachable!("ISC4Lot.is_historical")
    }
    fn set_historical(&self, _a0: bool) {
        unreachable!("ISC4Lot.set_historical")
    }
    fn get_vacate_reason(&self) -> Lot_VacateReason {
        unreachable!("ISC4Lot.get_vacate_reason")
    }
    fn get_building_type(&self, include_neighbors: bool) -> i32 {
        lg(format!("{}.get_building_type {}", self.name, u8::from(include_neighbors)));
        self.bt
    }
    fn set_building_type(&self, _a0: u32) {
        unreachable!("ISC4Lot.set_building_type")
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("ISC4Lot.get_building")
    }
    fn get_lot_occupants(&self, _a0: &mut Vec<Rc<dyn OccupantInterface>>) {
        unreachable!("ISC4Lot.get_lot_occupants")
    }
    fn get_capacity_by_wealth(&self, _a0: BuildingOccupant_WealthType) -> i32 {
        unreachable!("ISC4Lot.get_capacity_by_wealth")
    }
    fn get_capacity_by_developer_type(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
        include_neighbors: bool,
    ) -> i32 {
        lg(format!(
            "{}.get_capacity_by_developer_type {} {}",
            self.name,
            developer_type.0.cast_signed(),
            u8::from(include_neighbors)
        ));
        self.cap
    }
    fn get_available_capacity(
        &self,
        developer_type: BuildingDevelopmentSimulator_DeveloperType,
        include_neighbors: bool,
    ) -> i32 {
        lg(format!(
            "{}.get_available_capacity {} {}",
            self.name,
            developer_type.0.cast_signed(),
            u8::from(include_neighbors)
        ));
        self.avail
    }
    fn get_population(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unreachable!("ISC4Lot.get_population")
    }
    fn get_populations(&self) -> Vec<BTreeMap<u32, u16>> {
        unreachable!("ISC4Lot.get_populations")
    }
    fn set_population(&self, developer_type: BuildingDevelopmentSimulator_DeveloperType, population: u16) -> bool {
        lg(format!("{}.set_population {} {population}", self.name, developer_type.0.cast_signed()));
        true
    }
    fn get_travel_population(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unreachable!("ISC4Lot.get_travel_population")
    }
    fn reset_travel_population(&self) {
        unreachable!("ISC4Lot.reset_travel_population")
    }
    fn add_travel_population(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4Lot.add_travel_population")
    }
    fn get_travel_designate(&self) -> Option<Rc<dyn LotInterface>> {
        unreachable!("ISC4Lot.get_travel_designate")
    }
    fn set_travel_designate(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4Lot.set_travel_designate")
    }
    fn get_occupancy(&self) -> f32 {
        unreachable!("ISC4Lot.get_occupancy")
    }
    fn get_occupancy_by_type(&self, _a0: &mut BTreeMap<u32, Percentage>) {
        unreachable!("ISC4Lot.get_occupancy_by_type")
    }
    fn get_travel_jobs(&self, _a0: BuildingOccupant_WealthType) -> f32 {
        unreachable!("ISC4Lot.get_travel_jobs")
    }
    fn get_jobs(&self, _a0: &mut [f32; 4]) -> f32 {
        unreachable!("ISC4Lot.get_jobs")
    }
    fn get_needs_power(&self) -> bool {
        unreachable!("ISC4Lot.get_needs_power")
    }
    fn get_has_power(&self) -> bool {
        unreachable!("ISC4Lot.get_has_power")
    }
    fn set_has_power(&self, _a0: bool) {
        unreachable!("ISC4Lot.set_has_power")
    }
    fn get_vertices_are_locked(&self) -> bool {
        unreachable!("ISC4Lot.get_vertices_are_locked")
    }
    fn set_vertices_are_locked(&self, _a0: bool) {
        unreachable!("ISC4Lot.set_vertices_are_locked")
    }
}
impl LotConfigurationInterface for Fk {
    fn get_id(&self) -> i32 {
        unreachable!("ISC4LotConfiguration.get_id")
    }
    fn get_name(&self, _a0: &mut EngineString) {
        unreachable!("ISC4LotConfiguration.get_name")
    }
    fn belongs_to_family(&self, _a0: u32) -> bool {
        unreachable!("ISC4LotConfiguration.belongs_to_family")
    }
    fn get_family_id_array(&self) -> Rc<Vec<u32>> {
        unreachable!("ISC4LotConfiguration.get_family_id_array")
    }
    fn get_size(&self, _a0: &mut u32, _a1: &mut u32) {
        unreachable!("ISC4LotConfiguration.get_size")
    }
    fn get_maximum_slope(&self) -> f32 {
        unreachable!("ISC4LotConfiguration.get_maximum_slope")
    }
    fn get_minimum_slope(&self) -> f32 {
        unreachable!("ISC4LotConfiguration.get_minimum_slope")
    }
    fn get_maximum_slope_before_foundation(&self) -> f32 {
        unreachable!("ISC4LotConfiguration.get_maximum_slope_before_foundation")
    }
    fn get_growth_stage(&self) -> i32 {
        lg(format!("{}.get_growth_stage", self.name));
        self.stage
    }
    fn get_min_building_capacity(&self) -> i32 {
        lg(format!("{}.get_min_building_capacity", self.name));
        self.minc
    }
    fn get_max_building_capacity(&self) -> i32 {
        lg(format!("{}.get_max_building_capacity", self.name));
        self.maxc
    }
    fn is_compatible_with_water(&self) -> bool {
        unreachable!("ISC4LotConfiguration.is_compatible_with_water")
    }
    fn is_compatible_with_zone_type(&self, _a0: i32) -> bool {
        unreachable!("ISC4LotConfiguration.is_compatible_with_zone_type")
    }
    fn is_compatible_with_wealth_type(&self, wealth_type: i32) -> bool {
        lg(format!("{}.is_compatible_with_wealth_type {wealth_type}", self.name));
        self.wealth_ok
    }
    fn is_compatible_with_purpose_type(&self, purpose_type: i32) -> bool {
        lg(format!("{}.is_compatible_with_purpose_type {purpose_type}", self.name));
        self.purpose_ok
    }
    fn is_compatible_with_style(&self, style: u32) -> bool {
        lg(format!("{}.is_compatible_with_style {}", self.name, style.cast_signed()));
        self.styles.contains(&style)
    }
    fn is_compatible_with_monopoly_piece_use(&self, _a0: u32) -> bool {
        unreachable!("ISC4LotConfiguration.is_compatible_with_monopoly_piece_use")
    }
    fn is_do_construction(&self) -> bool {
        unreachable!("ISC4LotConfiguration.is_do_construction")
    }
    fn get_required_roads(&self, out_roads: &mut Vec<bool>) {
        out_roads.clear();
        for k in 0..4 {
            out_roads.push(self.roads.get() >> k & 1 != 0);
        }
    }
    fn get_lot_configuration_object_count(&self) -> u64 {
        unreachable!("ISC4LotConfiguration.get_lot_configuration_object_count")
    }
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        unreachable!("ISC4LotConfiguration.get_lot_configuration_object_array")
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        lg(format!("{}.get_primary_building_configuration_object", self.name));
        if self.bco { Some(Rc::new(LotConfigObject::default())) } else { None }
    }
    fn get_primary_base_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        unreachable!("ISC4LotConfiguration.get_primary_base_configuration_object")
    }
    fn get_primary_foundation_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        unreachable!("ISC4LotConfiguration.get_primary_foundation_configuration_object")
    }
    fn has_objects_of_type(&self, _a0: i32) -> bool {
        unreachable!("ISC4LotConfiguration.has_objects_of_type")
    }
    fn get_retaining_wall_id_array(&self) -> Rc<Vec<u32>> {
        unreachable!("ISC4LotConfiguration.get_retaining_wall_id_array")
    }
    fn get_fence_id_array(&self) -> Rc<Vec<u32>> {
        unreachable!("ISC4LotConfiguration.get_fence_id_array")
    }
    fn get_fence_segment_position_array(&self) -> Rc<Vec<GridRect<i8>>> {
        unreachable!("ISC4LotConfiguration.get_fence_segment_position_array")
    }
    fn load(&self, _a0: &PersistResourceKey, _a1: u8) -> bool {
        unreachable!("ISC4LotConfiguration.load")
    }
    fn save(&self, _a0: &PersistResourceKey, _a1: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        unreachable!("ISC4LotConfiguration.save")
    }
}
impl BuildingDevelopmentSimulatorInterface for Fk {
    fn init(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.shutdown")
    }
    fn location_is_ok_for_new_building(&self, _a0: u32, _a1: f32, _a2: f32) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.location_is_ok_for_new_building")
    }
    fn add_new_building_occupant(&self, _a0: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.add_new_building_occupant")
    }
    fn add_new_building_occupant_at(
        &self,
        _a0: u32,
        _a1: &mut [f32; 3],
        _a2: i32,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.add_new_building_occupant_at")
    }
    fn add_new_building_occupant_cell(
        &self,
        _a0: u32,
        _a1: i32,
        _a2: i32,
        _a3: i32,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.add_new_building_occupant_cell")
    }
    fn get_cost_of_occupant_demolition(&self, _a0: Option<&Rc<dyn BuildingOccupantInterface>>, _a1: u32) -> i64 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_cost_of_occupant_demolition")
    }
    fn get_all_building_types(&self, _a0: Option<&mut [u32]>, _a1: &mut u32) {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_all_building_types")
    }
    fn get_all_building_types_vec(&self, _a0: &mut Vec<u32>) {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_all_building_types_vec")
    }
    fn get_all_building_family_types(&self, _a0: &mut Vec<u32>) {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_all_building_family_types")
    }
    fn get_building_key_from_type(&self, _a0: u32, _a1: &mut PersistResourceKey) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_key_from_type")
    }
    fn is_building_type_valid(&self, _a0: u32) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.is_building_type_valid")
    }
    fn is_building_family_type_valid(&self, _a0: u32) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.is_building_family_type_valid")
    }
    fn get_building_types_by_filter(
        &self,
        _a0: &mut UnorderedSet<u32>,
        _a1: Option<&Rc<dyn BuildingTypeFilter>>,
    ) -> u32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_types_by_filter")
    }
    fn get_building_types_by_family(&self, _a0: &mut UnorderedSet<u32>, _a1: u32) -> u64 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_types_by_family")
    }
    fn get_building_types_by_family_vec(&self, _a0: &mut Vec<u32>, _a1: u32) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_types_by_family_vec")
    }
    fn is_building_in_family(&self, _a0: u32, _a1: u32) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.is_building_in_family")
    }
    fn get_all_foundation_types(&self, _a0: &mut Vec<u32>) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_all_foundation_types")
    }
    fn get_foundation_key_from_type(&self, _a0: u32, _a1: &mut PersistResourceKey) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_foundation_key_from_type")
    }
    fn add_new_foundation_occupant(&self, _a0: Option<&Rc<dyn FoundationOccupantInterface>>) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.add_new_foundation_occupant")
    }
    fn add_new_foundation_occupant_at(
        &self,
        _a0: u32,
        _a1: i32,
        _a2: &[f32; 3],
        _a3: f32,
        _a4: f32,
        _a5: i32,
        _a6: f32,
    ) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.add_new_foundation_occupant_at")
    }
    fn demolish_foundation_occupant(&self, _a0: Option<&Rc<dyn FoundationOccupantInterface>>, _a1: u32) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.demolish_foundation_occupant")
    }
    fn get_cost_of_occupant_demolition_foundation(
        &self,
        _a0: Option<&Rc<dyn FoundationOccupantInterface>>,
        _a1: u32,
    ) -> i64 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_cost_of_occupant_demolition_foundation")
    }
    fn load_foundation_properties(&self, _a0: Option<&Rc<dyn FoundationOccupantInterface>>, _a1: u32) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.load_foundation_properties")
    }
    fn get_all_lot_retaining_wall_types(&self, _a0: &mut Vec<u32>) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_all_lot_retaining_wall_types")
    }
    fn get_lot_retaining_wall_key_from_type(&self, _a0: u32, _a1: &mut PersistResourceKey) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_lot_retaining_wall_key_from_type")
    }
    fn load_lot_retaining_wall_properties(
        &self,
        _a0: Option<&Rc<dyn LotRetainingWallOccupantInterface>>,
        _a1: u32,
    ) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.load_lot_retaining_wall_properties")
    }
    fn get_developer_type(
        &self,
        _a0: BuildingOccupant_PurposeType,
        _a1: BuildingOccupant_WealthType,
    ) -> BuildingDevelopmentSimulator_DeveloperType {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_developer_type")
    }
    fn get_wealth(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> BuildingOccupant_WealthType {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_wealth")
    }
    fn get_developer(
        &self,
        _a0: BuildingOccupant_PurposeType,
        _a1: BuildingOccupant_WealthType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_developer")
    }
    fn get_developer_by_type(
        &self,
        _a0: BuildingDevelopmentSimulator_DeveloperType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        // No developer exists for the type (see the B0404 case).
        None
    }
    fn get_developers(&self) -> BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_developers")
    }
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_tract_developer")
    }
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_lot_developer")
    }
    fn get_exemplar_name(&self, _a0: u32) -> EngineString {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_exemplar_name")
    }
    fn get_building_name(&self, _a0: u32) -> EngineString {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_name")
    }
    fn get_building_profile(&self, profile_key: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        lg(format!("{}.get_building_profile {}", self.name, profile_key.cast_signed()));
        Rc::new(BuildingProfile { purpose: profile_key >> 8, wealth: profile_key & 0xff, ..Default::default() })
    }
    fn get_building_profile_ptr(&self, _a0: u32) -> Option<Rc<BuildingOccupant_BuildingProfile>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_profile_ptr")
    }
    fn get_building_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_map")
    }
    fn get_building_map_key(&self, _a0: u32) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_map_key")
    }
    fn get_building_map_key_by_type(&self, _a0: BuildingOccupant_PurposeType, _a1: BuildingOccupant_WealthType) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_building_map_key_by_type")
    }
    fn get_special_buildings(&self) -> Vec<Rc<dyn OccupantInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_special_buildings")
    }
    fn get_max_capacity(
        &self,
        _a0: ZoneManager_ZoneType,
        _a1: BuildingOccupant_PurposeType,
        _a2: BuildingOccupant_WealthType,
    ) -> f32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_max_capacity")
    }
    fn is_suitable_for_construction(
        &self,
        _a0: &BuildingDevelopmentSimulator_ConstructionProfile,
        _a1: &mut BuildingDevelopmentSimulator_ReasonForFailure,
    ) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.is_suitable_for_construction")
    }
    fn plop_building(
        &self,
        _a0: &BuildingDevelopmentSimulator_ConstructionProfile,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("ISC4BuildingDevelopmentSimulator.plop_building")
    }
    fn get_free_construction_resources(&self) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_free_construction_resources")
    }
    fn get_total_construction_resources(&self) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_total_construction_resources")
    }
    fn claim_construction_resources(&self, _a0: u16) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.claim_construction_resources")
    }
    fn release_construction_resources(&self, _a0: u16) {
        unreachable!("ISC4BuildingDevelopmentSimulator.release_construction_resources")
    }
    fn get_day_of_last_successful_build(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_day_of_last_successful_build")
    }
    fn get_stage_population_multiplier(&self) -> f32 {
        unreachable!("ISC4BuildingDevelopmentSimulator.get_stage_population_multiplier")
    }
    fn cheat_ignore_plumbing(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.cheat_ignore_plumbing")
    }
    fn cheat_ignore_power(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.cheat_ignore_power")
    }
    fn cheat_ignore_caps(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.cheat_ignore_caps")
    }
    fn cheat_debug_growth(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.cheat_debug_growth")
    }
    fn cheat_coffee_bar(&self) -> bool {
        unreachable!("ISC4BuildingDevelopmentSimulator.cheat_coffee_bar")
    }
}
impl LotDeveloperInterface for Fk {
    fn init(&self) -> bool {
        unreachable!("ISC4LotDeveloper.init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4LotDeveloper.shutdown")
    }
    fn get_simulator_type(&self) -> i32 {
        unreachable!("ISC4LotDeveloper.get_simulator_type")
    }
    fn start_construction(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: u32,
        _a3: bool,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.start_construction")
    }
    fn construct_default_lot(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: u32,
        _a3: bool,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.construct_default_lot")
    }
    fn abandon_building(&self, lot: Option<&Rc<dyn LotInterface>>, vacate_reason: Lot_VacateReason) {
        lg(format!(
            "{}.abandon_building {} {}",
            self.name,
            lot.map_or_else(|| "null".into(), name_of),
            vacate_reason.0
        ));
    }
    fn reoccupy_building(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: BuildingDevelopmentSimulator_DeveloperType,
    ) -> i32 {
        unreachable!("ISC4LotDeveloper.reoccupy_building")
    }
    fn change_building(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: u32) {
        unreachable!("ISC4LotDeveloper.change_building")
    }
    fn remove_building_zot_prop(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.remove_building_zot_prop")
    }
    fn start_demolish_lot(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.start_demolish_lot")
    }
    fn end_demolish_lot(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.end_demolish_lot")
    }
    fn explode_lot(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: bool) -> i32 {
        unreachable!("ISC4LotDeveloper.explode_lot")
    }
    fn get_terrain_altitude_by_vertex(&self, _a0: i32, _a1: i32, _a2: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_terrain_altitude_by_vertex")
    }
    fn get_lowest_or_highest_area_altitude_by_int_rect(&self, _a0: &GridRect<i32>, _a1: bool, _a2: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_lowest_or_highest_area_altitude_by_int_rect")
    }
    fn get_lowest_or_highest_area_altitude_by_float_rect(&self, _a0: &GridRect<f32>, _a1: bool, _a2: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_lowest_or_highest_area_altitude_by_float_rect")
    }
    fn get_average_area_altitude(&self, _a0: &GridRect<i32>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_average_area_altitude")
    }
    fn level_area_internal_vertices(
        &self,
        _a0: &GridRect<i32>,
        _a1: f32,
        _a2: bool,
        _a3: bool,
        _a4: Option<&Rc<dyn LotInterface>>,
    ) -> i32 {
        unreachable!("ISC4LotDeveloper.level_area_internal_vertices")
    }
    fn level_bordering_vertices(&self, _a0: &GridRect<i32>, _a1: f32, _a2: bool, _a3: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.level_bordering_vertices")
    }
    fn attempt_area_levelling(
        &self,
        _a0: &GridRect<i32>,
        _a1: f32,
        _a2: bool,
        _a3: bool,
        _a4: f32,
        _a5: Option<&Rc<dyn LotInterface>>,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.attempt_area_levelling")
    }
    fn get_occupant_cell_coverage(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: &mut GridRect<i32>) -> bool {
        unreachable!("ISC4LotDeveloper.get_occupant_cell_coverage")
    }
    fn is_area_developed(&self, _a0: &GridRect<i32>) -> bool {
        unreachable!("ISC4LotDeveloper.is_area_developed")
    }
    fn is_lot_developed(&self, _a0: Option<&Rc<dyn LotInterface>>) -> bool {
        unreachable!("ISC4LotDeveloper.is_lot_developed")
    }
    fn is_area_flat(&self, _a0: &GridRect<i32>, _a1: bool) -> bool {
        unreachable!("ISC4LotDeveloper.is_area_flat")
    }
    fn is_lot_flat(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: bool) -> bool {
        unreachable!("ISC4LotDeveloper.is_lot_flat")
    }
    fn get_area_altitude_range(&self, _a0: &GridRect<i32>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_area_altitude_range")
    }
    fn get_lot_altitude_range(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_lot_altitude_range")
    }
    fn get_area_slope(&self, _a0: &GridRect<i32>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_area_slope")
    }
    fn get_lot_slope(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_lot_slope")
    }
    fn get_occupant_slope(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: bool) -> f32 {
        unreachable!("ISC4LotDeveloper.get_occupant_slope")
    }
    fn get_lot_development_cost(&self, _a0: &GridRect<i32>) -> i64 {
        unreachable!("ISC4LotDeveloper.get_lot_development_cost")
    }
    fn remove_lot_from_its_business_unit(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.remove_lot_from_its_business_unit")
    }
    fn update_travel_designates(&self, _a0: &mut Option<Rc<dyn BusinessUnitInterface>>) {
        unreachable!("ISC4LotDeveloper.update_travel_designates")
    }
    fn update_travel_populations(&self, _a0: Option<&Rc<dyn BusinessUnitInterface>>) {
        unreachable!("ISC4LotDeveloper.update_travel_populations")
    }
    fn needs_anchor_building(&self, _a0: &GridRect<i32>, _a1: BuildingOccupant_PurposeType) -> bool {
        unreachable!("ISC4LotDeveloper.needs_anchor_building")
    }
    fn update_lot_elements(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: u32) -> bool {
        unreachable!("ISC4LotDeveloper.update_lot_elements")
    }
    fn get_first_building(&self, _a0: Option<&Rc<dyn LotInterface>>) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("ISC4LotDeveloper.get_first_building")
    }
    fn get_position_for_lot_configuration_object(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: &LotConfigObject,
        _a3: &mut [f32; 3],
        _a4: &mut i32,
    ) {
        unreachable!("ISC4LotDeveloper.get_position_for_lot_configuration_object")
    }
    fn get_position_for_building(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: &mut [f32; 3], _a2: &mut i32) {
        unreachable!("ISC4LotDeveloper.get_position_for_building")
    }
    fn get_lot_base_texture_occupant(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: &mut Option<Rc<dyn LotBaseTextureOccupantInterface>>,
        _a2: bool,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.get_lot_base_texture_occupant")
    }
    fn get_boundary_lot_texture(&self, _a0: &LotDeveloper_BoundaryType, _a1: &mut u32, _a2: &mut u8, _a3: &mut bool) {
        unreachable!("ISC4LotDeveloper.get_boundary_lot_texture")
    }
    fn set_empty_lot_base_texture(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("ISC4LotDeveloper.set_empty_lot_base_texture")
    }
    fn set_normal_lot_base_texture(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: bool,
    ) {
        unreachable!("ISC4LotDeveloper.set_normal_lot_base_texture")
    }
    fn update_lot_base_texture_occupant(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: bool) -> bool {
        unreachable!("ISC4LotDeveloper.update_lot_base_texture_occupant")
    }
    fn get_force_empty_lot_base_textures(&self) -> bool {
        unreachable!("ISC4LotDeveloper.get_force_empty_lot_base_textures")
    }
    fn set_force_empty_lot_base_textures(&self, _a0: bool) {
        unreachable!("ISC4LotDeveloper.set_force_empty_lot_base_textures")
    }
    fn get_foundation_by_occupant(
        &self,
        _a0: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        unreachable!("ISC4LotDeveloper.get_foundation_by_occupant")
    }
    fn get_foundation_by_standard_city_cell(
        &self,
        _a0: i32,
        _a1: i32,
        _a2: i32,
    ) -> Option<Rc<dyn FoundationOccupantInterface>> {
        unreachable!("ISC4LotDeveloper.get_foundation_by_standard_city_cell")
    }
    fn get_foundation_by_position(&self, _a0: i32, _a1: f32, _a2: f32) -> Option<Rc<dyn FoundationOccupantInterface>> {
        unreachable!("ISC4LotDeveloper.get_foundation_by_position")
    }
    fn get_lot_foundation(&self, _a0: Option<&Rc<dyn LotInterface>>) -> Option<Rc<dyn FoundationOccupantInterface>> {
        unreachable!("ISC4LotDeveloper.get_lot_foundation")
    }
    fn remove_foundation(&self, _a0: i32, _a1: f32, _a2: f32) -> bool {
        unreachable!("ISC4LotDeveloper.remove_foundation")
    }
    fn remove_lot_foundation(&self, _a0: i32, _a1: i32) -> bool {
        unreachable!("ISC4LotDeveloper.remove_lot_foundation")
    }
    fn add_lot_foundation(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: u32,
        _a2: bool,
        _a3: bool,
        _a4: bool,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.add_lot_foundation")
    }
    fn add_lot_foundation_by_configuration(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
        _a2: bool,
        _a3: bool,
        _a4: bool,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.add_lot_foundation_by_configuration")
    }
    fn is_lot_object_foundation_required(&self, _a0: &[f32; 3], _a1: &[f32; 3]) -> bool {
        unreachable!("ISC4LotDeveloper.is_lot_object_foundation_required")
    }
    fn is_lot_object_foundation_required_occupant(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!("ISC4LotDeveloper.is_lot_object_foundation_required_occupant")
    }
    fn add_building_foundation(&self, _a0: Option<&Rc<dyn BuildingOccupantInterface>>, _a1: u32) -> bool {
        unreachable!("ISC4LotDeveloper.add_building_foundation")
    }
    fn add_building_foundation_by_configuration(
        &self,
        _a0: Option<&Rc<dyn BuildingOccupantInterface>>,
        _a1: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.add_building_foundation_by_configuration")
    }
    fn remove_building_foundation(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!("ISC4LotDeveloper.remove_building_foundation")
    }
    fn update_lot_foundation(&self, _a0: Option<&Rc<dyn LotInterface>>) -> bool {
        unreachable!("ISC4LotDeveloper.update_lot_foundation")
    }
    fn update_lot_retaining_walls(&self, _a0: Option<&Rc<dyn LotInterface>>) -> i32 {
        unreachable!("ISC4LotDeveloper.update_lot_retaining_walls")
    }
    fn create_lot_prop(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: u32,
        _a2: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        unreachable!("ISC4LotDeveloper.create_lot_prop")
    }
    fn get_lot_configuration_object_occupant(
        &self,
        _a0: Option<&Rc<dyn LotInterface>>,
        _a1: u32,
        _a2: &mut Option<Rc<dyn OccupantInterface>>,
    ) -> bool {
        unreachable!("ISC4LotDeveloper.get_lot_configuration_object_occupant")
    }
}
impl OStream for Fk {
    fn flush(&self) {
        unreachable!("IGZOStream.flush")
    }
    fn set_sint8(&self, _a0: i8) -> bool {
        unreachable!("IGZOStream.set_sint8")
    }
    fn set_uint8(&self, byte: u8) -> bool {
        lg(format!("{}.set_uint8 {byte}", self.name));
        true
    }
    fn set_sint16(&self, _a0: i16) -> bool {
        unreachable!("IGZOStream.set_sint16")
    }
    fn set_uint16(&self, word: u16) -> bool {
        lg(format!("{}.set_uint16 {word}", self.name));
        true
    }
    fn set_sint32(&self, number: i32) -> bool {
        lg(format!("{}.set_sint32 {number}", self.name));
        true
    }
    fn set_uint32(&self, unsigned_int: u32) -> bool {
        lg(format!("{}.set_uint32 {unsigned_int}", self.name));
        true
    }
    fn set_sint64(&self, _a0: i64) -> bool {
        unreachable!("IGZOStream.set_sint64")
    }
    fn set_uint64(&self, _a0: u64) -> bool {
        unreachable!("IGZOStream.set_uint64")
    }
    fn set_float32(&self, _a0: f32) -> bool {
        unreachable!("IGZOStream.set_float32")
    }
    fn set_float64(&self, _a0: f64) -> bool {
        unreachable!("IGZOStream.set_float64")
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        unreachable!("IGZOStream.set_rz_char_str")
    }
    fn set_gz_str(&self, _a0: &EngineString) -> bool {
        unreachable!("IGZOStream.set_gz_str")
    }
    fn set_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("IGZOStream.set_gz_serializable")
    }
    fn set_void(&self, _: &[u8]) -> bool {
        unreachable!("IGZOStream.set_void")
    }
    fn get_error(&self) -> bool {
        lg(format!("{}.get_error", self.name));
        self.error
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("IGZOStream.set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("IGZOStream.get_user_data")
    }
}
impl IStream for Fk {
    fn skip(&self, _a0: u32) -> bool {
        unreachable!("IGZIStream.skip")
    }
    fn get_sint8(&self, _a0: &mut i8) -> bool {
        unreachable!("IGZIStream.get_sint8")
    }
    fn get_uint8(&self, out_byte: &mut u8) -> bool {
        lg(format!("{}.get_uint8", self.name));
        if let Some(v) = self.q.borrow_mut().pop_front() {
            *out_byte = v.trunc::<u8>();
        }
        true
    }
    fn get_sint16(&self, _a0: &mut i16) -> bool {
        unreachable!("IGZIStream.get_sint16")
    }
    fn get_uint16(&self, out_word: &mut u16) -> bool {
        lg(format!("{}.get_uint16", self.name));
        if let Some(v) = self.q.borrow_mut().pop_front() {
            *out_word = v.trunc::<u16>();
        }
        true
    }
    fn get_sint32(&self, out_int: &mut i32) -> bool {
        lg(format!("{}.get_sint32", self.name));
        if let Some(v) = self.q.borrow_mut().pop_front() {
            *out_int = v.cast_signed();
        }
        true
    }
    fn get_uint32(&self, out_unsigned: &mut u32) -> bool {
        lg(format!("{}.get_uint32", self.name));
        if let Some(v) = self.q.borrow_mut().pop_front() {
            *out_unsigned = v;
        }
        true
    }
    fn get_sint64(&self, _a0: &mut i64) -> bool {
        unreachable!("IGZIStream.get_sint64")
    }
    fn get_uint64(&self, _a0: &mut u64) -> bool {
        unreachable!("IGZIStream.get_uint64")
    }
    fn get_float32(&self, _a0: &mut f32) -> bool {
        unreachable!("IGZIStream.get_float32")
    }
    fn get_float64(&self, _a0: &mut f64) -> bool {
        unreachable!("IGZIStream.get_float64")
    }
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!("IGZIStream.get_rz_char_str")
    }
    fn get_gz_str(&self, _a0: &mut EngineString) -> bool {
        unreachable!("IGZIStream.get_gz_str")
    }
    fn get_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!("IGZIStream.get_gz_serializable")
    }
    fn get_void(&self, _: &mut [u8]) -> bool {
        unreachable!("IGZIStream.get_void")
    }
    fn get_error(&self) -> bool {
        lg(format!("{}.get_error", self.name));
        self.error
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!("IGZIStream.set_user_data")
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("IGZIStream.get_user_data")
    }
}

struct World {
    lm: Rc<Fk>,
    bds: Rc<Fk>,
    ld: Rc<Fk>,
}

fn new_t(w: &World) -> Rc<TractDeveloper> {
    let t = TractDeveloper::new();
    *t.building_development_sim.borrow_mut() = Some(w.bds.clone() as Rc<dyn BuildingDevelopmentSimulatorInterface>);
    *t.lot_developer.borrow_mut() = Some(w.ld.clone() as Rc<dyn LotDeveloperInterface>);
    *t.lot_manager.borrow_mut() = Some(w.lm.clone() as Rc<dyn LotManager>);
    t
}

/// B0404: `GetLastFailedBuild` and `GetLastSuccessfulBuild` look up the developer for the type and call the desirability map without a null check, so a growth record for a type with no developer would crash the query. This code returns "no record" instead.
#[test]
fn growth_record_without_developer_is_none_not_a_panic() {
    let w = World { lm: named("lm"), bds: named("bds"), ld: named("ld") };
    ctx().set_building_development_sim(Some(w.bds.clone() as Rc<dyn BuildingDevelopmentSimulatorInterface>));
    let t = new_t(&w);
    t.growth_records
        .borrow_mut()
        .entry(BuildingDevelopmentSimulator_DeveloperType(1))
        .or_default()
        .insert((0, 0), GrowthRecord::default());
    assert!(t.growth_record(0, 0, BuildingDevelopmentSimulator_DeveloperType(1)).is_none());
}
