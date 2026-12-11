//! `FakeCity`: the CityInterface getters the unit tests read, as stored values.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_api::*;
use framework::Object;
use framework::cast::*;

/// A city whose getters return whatever the builder stored. The values are the test's inputs rather than engine-computed results. Only the size setter is modelled, via [`FakeCity::with_size`].
#[derive(Default)]
pub struct FakeCity {
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    pub difficulty: Cell<i32>,
    pub size: Cell<(f32, f32)>,
    pub cell_width: Cell<(f32, f32)>,
    pub cell_count: Cell<(i32, i32)>,
    pub disaster_layer: RefCell<Option<Rc<dyn DisasterLayerInterface>>>,
    pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
    /// `GetEstablished` (a city founded and simulated at least once).
    pub established: Cell<bool>,
    /// DisableSave/EnableSave calls.
    pub save_disabled: Cell<u32>,
    pub save_enabled: Cell<u32>,
    pub automata_controllers: RefCell<Option<Rc<dyn AutomataControllerManagerInterface>>>,
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The cells `CellCenterToPosition` was asked for, in order.
    pub centered_cells: RefCell<Vec<(i32, i32)>>,
}

impl FakeCity {
    pub fn new() -> FakeCity {
        FakeCity::default()
    }

    pub fn with_occupant_manager(self, om: Rc<dyn OccupantManagerInterface>) -> FakeCity {
        *self.occupant_manager.borrow_mut() = Some(om);
        self
    }

    pub fn with_difficulty(self, level: i32) -> FakeCity {
        self.difficulty.set(level);
        self
    }

    /// Stores the size and derives the cell count as `size * 0.0625`, since cells are 16 m wide (the width the cell-width getters report).
    pub fn with_size(self, x: f32, z: f32) -> FakeCity {
        self.size.set((x, z));
        self.cell_count.set(((x * 0.0625).trunc_sat::<i32>(), (z * 0.0625).trunc_sat::<i32>()));
        self.cell_width.set((16.0, 16.0));
        self
    }

    pub fn with_disaster_layer(self, layer: Rc<dyn DisasterLayerInterface>) -> FakeCity {
        *self.disaster_layer.borrow_mut() = Some(layer);
        self
    }

    pub fn with_simulator(self, sim: Rc<dyn SimulatorInterface>) -> FakeCity {
        *self.simulator.borrow_mut() = Some(sim);
        self
    }

    pub fn established(self) -> FakeCity {
        self.established.set(true);
        self
    }

    pub fn rc(self) -> Rc<FakeCity> {
        Rc::new(self)
    }
}

impl FakeCity {
    fn widths(&self) -> (f32, f32) {
        let (w, d) = self.cell_width.get();
        (if w == 0.0 { 16.0 } else { w }, if d == 0.0 { 16.0 } else { d })
    }
}

impl Object for FakeCity {
    // A city answers CityInterface and Object, which is all the tests ask of it (a message
    // carrying the city is read as CityInterface).
    framework::interfaces! { FakeCity { dyn CityInterface, dyn Object } }
}

impl FakeCityInterface for FakeCity {
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        self.occupant_manager.borrow().clone()
    }
    fn get_difficulty_level(&self) -> i32 {
        self.difficulty.get()
    }
    fn size_x(&self) -> f32 {
        self.size.get().0
    }
    fn size_z(&self) -> f32 {
        self.size.get().1
    }
    fn cell_width_x(&self) -> f32 {
        self.cell_width.get().0
    }
    fn cell_width_z(&self) -> f32 {
        self.cell_width.get().1
    }
    fn cell_count_x(&self) -> i32 {
        self.cell_count.get().0
    }
    fn cell_count_z(&self) -> i32 {
        self.cell_count.get().1
    }
    fn get_established(&self) -> bool {
        self.established.get()
    }
    fn disable_save(&self) {
        self.save_disabled.set(self.save_disabled.get() + 1);
    }
    fn enable_save(&self) {
        self.save_enabled.set(self.save_enabled.get() + 1);
    }
    /// Converts a world position to cell coordinates using the cell width the city stores (16 m by default).
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32) {
        let (w, d) = self.widths();
        *cx = (x / w).floor().trunc_sat::<i32>();
        *cz = (z / d).floor().trunc_sat::<i32>();
    }
    /// The centre of the cell, recorded in `centered_cells`.
    fn cell_center_to_position(&self, x: i32, z: i32, px: &mut f32, pz: &mut f32) {
        self.centered_cells.borrow_mut().push((x, z));
        let (w, d) = self.widths();
        *px = (x.to_f32_lossy() + 0.5) * w;
        *pz = (z.to_f32_lossy() + 0.5) * d;
    }
    fn get_automata_controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        self.automata_controllers.borrow().clone()
    }
    // Getters for the city components that initialisation queries. This fake has none of them, so each returns `None`, which lets a World holding this city run city initialisation.
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        self.terrain.borrow().clone()
    }
    fn get_surface_water(&self) -> Option<Rc<dyn SurfaceWaterInterface>> {
        None
    }
    fn get_demolition_utility(&self) -> Option<Rc<dyn DemolitionInterface>> {
        None
    }
    fn get_dispatch_manager(&self) -> Option<Rc<dyn DispatchManagerInterface>> {
        None
    }
    fn get_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        None
    }
    fn get_prop_manager(&self) -> Option<Rc<dyn PropManagerInterface>> {
        None
    }
    fn get_zone_manager(&self) -> Option<Rc<dyn ZoneManagerInterface>> {
        None
    }
    fn get_lot_configuration_manager(&self) -> Option<Rc<dyn LotConfigurationManagerInterface>> {
        None
    }
    fn get_effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        self.effects_manager.borrow().clone()
    }
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        None
    }
    fn get_tract_developer(&self) -> Option<Rc<dyn TractDeveloperInterface>> {
        None
    }
    fn get_landfill_developer(&self) -> Option<Rc<dyn LandfillDeveloperInterface>> {
        None
    }
    fn get_airport_developer(&self) -> Option<Rc<dyn AirportDeveloperInterface>> {
        None
    }
    fn get_seaport_developer(&self) -> Option<Rc<dyn SeaportDeveloperInterface>> {
        None
    }
    fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
        None
    }
    fn get_tutorial_system(&self) -> Option<Rc<dyn TutorialSystemInterface>> {
        None
    }
    fn get_disaster_layer(&self) -> Option<Rc<dyn DisasterLayerInterface>> {
        self.disaster_layer.borrow().clone()
    }
    fn get_park_manager(&self) -> Option<Rc<dyn ParkManagerInterface>> {
        None
    }
    fn get_vehicle_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        None
    }
    fn get_pedestrian_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        None
    }
    fn get_aircraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        None
    }
    fn get_watercraft_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        None
    }
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        None
    }
    fn get_network_lot_manager(&self) -> Option<Rc<dyn NetworkLotManagerInterface>> {
        None
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        self.simulator.borrow().clone()
    }
    fn get_aura_simulator(&self) -> Option<Rc<dyn AuraSimulatorInterface>> {
        None
    }
    fn get_budget_simulator(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
        None
    }
    fn get_building_development_simulator(&self) -> Option<Rc<dyn BuildingDevelopmentSimulatorInterface>> {
        None
    }
    fn get_commercial_simulator(&self) -> Option<Rc<dyn CommercialSimulatorInterface>> {
        None
    }
    fn get_crime_simulator(&self) -> Option<Rc<dyn CrimeSimulatorInterface>> {
        None
    }
    fn get_demand_simulator(&self) -> Option<Rc<dyn DemandSimulatorInterface>> {
        None
    }
    fn get_fire_protection_simulator(&self) -> Option<Rc<dyn FireProtectionSimulatorInterface>> {
        None
    }
    fn get_flammability_simulator(&self) -> Option<Rc<dyn FlammabilitySimulatorInterface>> {
        None
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        None
    }
    fn get_industrial_simulator(&self) -> Option<Rc<dyn IndustrialSimulatorInterface>> {
        None
    }
    fn get_land_value_simulator(&self) -> Option<Rc<dyn LandValueSimulatorInterface>> {
        None
    }
    fn get_neighbors_simulator(&self) -> Option<Rc<dyn NeighborsSimulatorInterface>> {
        None
    }
    fn get_ordinance_simulator(&self) -> Option<Rc<dyn OrdinanceSimulatorInterface>> {
        None
    }
    fn get_plumbing_simulator(&self) -> Option<Rc<dyn PlumbingSimulatorInterface>> {
        None
    }
    fn get_police_simulator(&self) -> Option<Rc<dyn PoliceSimulatorInterface>> {
        None
    }
    fn get_pollution_simulator(&self) -> Option<Rc<dyn PollutionSimulatorInterface>> {
        None
    }
    fn get_power_simulator(&self) -> Option<Rc<dyn PowerSimulatorInterface>> {
        None
    }
    fn get_residential_simulator(&self) -> Option<Rc<dyn ResidentialSimulatorInterface>> {
        None
    }
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        None
    }
    fn get_weather_simulator(&self) -> Option<Rc<dyn WeatherSimulatorInterface>> {
        None
    }
    fn get_zone_developer(&self) -> Option<Rc<dyn ZoneDeveloperInterface>> {
        None
    }
    fn get_civic_building_simulator(&self) -> Option<Rc<dyn CivicBuildingSimulatorInterface>> {
        None
    }
    fn get_prop_developer(&self) -> Option<Rc<dyn PropDeveloperInterface>> {
        None
    }
    fn get24_hour_clock(&self) -> Option<Rc<dyn TwentyFourHourClockInterface>> {
        None
    }
    fn get_history_warehouse(&self) -> Option<Rc<dyn HistoryWarehouseInterface>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_api::CityInterface;

    #[test]
    fn stored_values_answer_through_city() {
        let c: Rc<dyn CityInterface> = FakeCity::new().with_size(1024.0, 512.0).with_difficulty(2).rc();
        assert_eq!((c.size_x(), c.size_z()), (1024.0, 512.0));
        assert_eq!((c.cell_count_x(), c.cell_count_z()), (64, 32));
        assert_eq!((c.cell_width_x(), c.cell_width_z()), (16.0, 16.0));
        assert_eq!(c.get_difficulty_level(), 2);
        assert!(c.get_occupant_manager().is_none());
        assert_eq!(framework::refcount::add_ref(&*c), 1, "Object defaults");
    }

    #[test]
    #[should_panic(expected = "fake CityInterface::get_city_serial_number")]
    fn other_methods_are_unreachable() {
        let c: Rc<dyn CityInterface> = FakeCity::new().rc();
        c.get_city_serial_number();
    }
}
