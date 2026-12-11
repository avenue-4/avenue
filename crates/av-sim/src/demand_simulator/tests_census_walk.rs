//! The census pass of `DoIdle`: the cell walk of a slice, the merge that ends it, and the census of
//! one cell (`PerformCensus`). Expected values worked out by hand from the original's
//! `DemandSimulator::DoIdle` and `DemandSimulator::PerformCensus`.
use super::*;
use ::av_lib::demand::Demand;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeLotInterface, FakeLotManager,
    FakeResidentialSimulatorInterface,
};

/// A virtual clock that does not move on this thread for the guard's life, so no slice runs out
/// of time whatever the milliseconds-to-cycles coefficient is.
struct FrozenClock;
impl FrozenClock {
    fn install() -> Self {
        framework::clock::uninstall_virtual();
        framework::clock::install_virtual(0);
        FrozenClock
    }
}
impl Drop for FrozenClock {
    fn drop(&mut self) {
        framework::clock::uninstall_virtual();
    }
}

/// A lot manager that logs the cells asked for and answers `lot` for each.
#[derive(Default)]
struct Cells(RefCell<Vec<(i32, i32)>>, Option<Rc<dyn LotInterface>>);
impl Object for Cells {}
impl FakeLotManager for Cells {
    fn get_lot(&self, x: i32, z: i32, include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        assert!(include_hidden);
        self.0.borrow_mut().push((x, z));
        self.1.clone()
    }
}

/// A demand simulator with `scan` as its cell scan and `cells` as its lot manager.
fn scanning(scan: CellScan, cells: &Rc<Cells>) -> Rc<DemandSimulator> {
    let t = DemandSimulator::new();
    *t.lot_manager.borrow_mut() = Some(cells.clone());
    t.st.borrow_mut().cell_scan = Some(Box::new(scan));
    t
}

/// Behaviour: a census slice starts on the scan's current cell, steps x by 12 up to the
/// rectangle's right edge, then starts the next row at the rectangle's left edge (here -12, while
/// the first row began at 0), and once past the bottom edge merges the census and moves the idle
/// stage to 2.
/// Why: `DoIdle` stage 1 takes the saved cell when the scan state is 0 (then sets it to 1), else
/// adds the step to x, wraps x to the minimum and adds the step to z, and sets the scan state to 2
/// and merges when z passes the maximum.
#[test]
fn a_census_slice_walks_every_twelfth_cell_row_by_row_then_merges() {
    let _clock = FrozenClock::install();
    let cells = Rc::new(Cells::default());
    let scan = CellScan { state_flags: 0, x: 0, z: 0, step: 12, min_x: -12, min_z: 0, max_x: 24, max_z: 12 };
    let t = scanning(scan, &cells);
    t.set_idle_state(1);
    t.do_idle(1000);
    assert_eq!(*cells.0.borrow(), [(0, 0), (12, 0), (24, 0), (-12, 12), (0, 12), (12, 12), (24, 12)]);
    assert_eq!(t.idle_state(), 2);
    let s = **t.st.borrow().cell_scan.as_ref().expect("cell scan");
    assert_eq!((s.state_flags, s.x, s.z), (2, -12, 24));
}

/// A demand `id` of region use `region_use`, filed in `t`.
fn demand(t: &DemandSimulator, id: u32, region_use: u32) -> Rc<Demand> {
    let d = Demand::gzcom_create();
    DemandInterface::set_id(&*d, id);
    d.set_region_use(Demand_RegionUse(region_use));
    *d.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
    t.add_demand_to_simulator(Some(d.clone() as Rc<dyn DemandInterface>));
    d
}

/// Behaviour: the merge gives each changed census value to its demand: the change goes to the new
/// supply of a region-use-1 demand and to the new demand of a region-use-2 demand, and a demand of
/// another use gets nothing. The stored census takes the new value only where a demand exists and
/// the value changed. A scan already in state 2 merges without asking for any cell.
/// Why: `DoIdle` walks the accumulated census beside the stored one; for a non-zero difference it
/// looks the key up in the demand map, calls `AddToSupplyValue` (use 1) or `AddToDemandValue` (use 2)
/// and stores the new value inside that lookup's branch.
#[test]
fn the_merge_moves_each_census_change_into_its_demand() {
    let _clock = FrozenClock::install();
    let cells = Rc::new(Cells::default());
    let scan = CellScan { state_flags: 2, x: 0, z: 0, step: 12, min_x: 0, min_z: 0, max_x: 24, max_z: 24 };
    let t = scanning(scan, &cells);
    let homes = demand(&t, 0x1011, 1);
    let workers = demand(&t, 0x2121, 2);
    let shops = demand(&t, 0x3111, 0);
    let plants = demand(&t, 0x4101, 2);
    let accumulated = [(0x1011, 5.0), (0x2121, 3.0), (0x3111, 9.0), (0x3121, 4.0), (0x4101, 6.0)];
    let stored = [(0x1011, 1.0), (0x2121, 3.0), (0x3111, 2.0), (0x3121, 0.0), (0x4101, 8.0)];
    t.st.borrow_mut().map_30 = accumulated.into_iter().collect();
    t.st.borrow_mut().census = stored.into_iter().collect();
    t.set_idle_state(1);
    t.do_idle(1000);
    assert!(cells.0.borrow().is_empty());
    assert_eq!(t.idle_state(), 2);
    assert_eq!((homes.query_new_supply(), homes.query_new_demand()), (4.0, 0.0));
    assert_eq!((workers.query_new_supply(), workers.query_new_demand()), (0.0, 0.0));
    assert_eq!((shops.query_new_supply(), shops.query_new_demand()), (0.0, 0.0));
    assert_eq!((plants.query_new_supply(), plants.query_new_demand()), (0.0, -2.0));
    let census: Vec<(u32, f32)> = t.st.borrow().census.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(census, [(0x1011, 5.0), (0x2121, 3.0), (0x3111, 9.0), (0x3121, 0.0), (0x4101, 6.0)]);
}

/// A city of 64 x 64 cells of 16 m.
struct City;
impl SimGridCity for City {
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// The cell the census looks at.
const CELL: (i32, i32) = (3, 5);

/// A lot whose building (type 0x77 when it has one) holds `capacity` for its developer type.
struct Lot {
    has_capacity: bool,
    building: i32,
    wealth: u32,
    capacity: i32,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn has_capacity(&self) -> bool {
        self.has_capacity
    }
    fn get_building_type(&self, use_configuration: bool) -> i32 {
        assert!(use_configuration);
        self.building
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(self.wealth)
    }
    fn get_capacity_by_developer_type(
        &self,
        _developer_type: BuildingDevelopmentSimulator_DeveloperType,
        use_configuration: bool,
    ) -> i32 {
        assert!(!use_configuration);
        self.capacity
    }
}

/// A developer whose desirability map holds `0` at [`CELL`].
struct Developer(Rc<dyn SimGridInterface<i16>>);
impl Object for Developer {}
impl FakeGrowthDeveloperInterface for Developer {
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        Some(self.0.clone())
    }
}

/// Building type 0x77 has purpose `0`; the developer types are R$$ 0x1020 (purpose 1, wealth 2)
/// and CS$ 0x3110 (purpose 2, wealth 1).
struct Bds(u32, Rc<dyn GrowthDeveloperInterface>);
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_profile(&self, building_type: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        assert_eq!(building_type, 0x77);
        Rc::new(BuildingOccupant_BuildingProfile { purpose: self.0, ..Default::default() })
    }
    fn get_developer_type(
        &self,
        purpose: BuildingOccupant_PurposeType,
        wealth: BuildingOccupant_WealthType,
    ) -> BuildingDevelopmentSimulator_DeveloperType {
        let t = match (purpose.0, wealth.0) {
            (1, 2) => 0x1020,
            (2, 1) => 0x3110,
            other => panic!("no developer type for {other:?}"),
        };
        BuildingDevelopmentSimulator_DeveloperType(t)
    }
    fn get_developer_by_type(
        &self,
        _developer_type: BuildingDevelopmentSimulator_DeveloperType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        Some(self.1.clone())
    }
}

/// Every cell has a workforce share of 0.6 and the equilibrium quality `0`.
struct Residents(f32);
impl Object for Residents {}
impl FakeResidentialSimulatorInterface for Residents {
    fn get_cell_workforce_percent(&self, x: u32, z: u32) -> f32 {
        assert_eq!((x, z), (3, 5));
        0.6
    }
    fn get_cell_eq(&self, x: u32, z: u32) -> f32 {
        assert_eq!((x, z), (3, 5));
        self.0
    }
}

/// The census accumulator after counting [`CELL`] holding `lot` of purpose `purpose`, with the
/// desirability `desirability` there and the equilibrium quality `eq`.
fn census(lot: Lot, purpose: u32, desirability: i16, eq: f32) -> Vec<(u32, f32)> {
    let map = SimGrid::<i16>::new();
    map.set_tract_size_on(1, &City);
    let map: Rc<dyn SimGridInterface<i16>> = map;
    map.get_grid_data()[3][5].set(desirability);
    let cells = Rc::new(Cells(RefCell::default(), Some(Rc::new(lot))));
    let scan = CellScan { state_flags: 0, x: 0, z: 0, step: 12, min_x: 0, min_z: 0, max_x: 63, max_z: 63 };
    let t = scanning(scan, &cells);
    *t.building_development_sim.borrow_mut() = Some(Rc::new(Bds(purpose, Rc::new(Developer(map)))));
    *t.residential_sim.borrow_mut() = Some(Rc::new(Residents(eq)));
    t.st.borrow_mut().map_30.insert(0x3111, 5.0);
    t.perform_census(CELL.0, CELL.1);
    t.st.borrow().map_30.iter().map(|(k, v)| (*k, *v)).collect()
}

/// A lot with a building of type 0x77 of `wealth` holding `capacity`.
fn lot(wealth: u32, capacity: i32) -> Lot {
    Lot { has_capacity: true, building: 0x77, wealth, capacity }
}

/// Behaviour: a commercial lot adds its capacity, taken as a 16-bit unsigned number (65566 is 30),
/// times the desirability / 100 clamped to 0..1, to the census slot of its developer type + 1.
/// Why: `PerformCensus` reads the developer's desirability as a short, divides it by 100, clamps it,
/// truncates `GetCapacityByDeveloperType` to an unsigned short and adds the product to the
/// accumulator at developer type + 1.
#[test]
fn a_commercial_lot_counts_its_desirable_capacity() {
    assert_eq!(census(lot(1, 65566), 2, 250, 0.0), [(0x3111, 35.0)]);
    assert_eq!(census(lot(1, 30), 2, 50, 0.0), [(0x3111, 20.0)]);
    assert_eq!(census(lot(1, 30), 2, -40, 0.0), [(0x3111, 5.0)]);
}

/// Behaviour: a residential lot adds its desirable capacity (200 * 0.5 = 100) to 0x1001 + wealth *
/// 16 and the cell's workforce share of it to 0x2100 + wealth * 16 + the quality level. The level is
/// the quality as a byte / 50.1 + 1, truncated and clamped to 1..4: quality 120 gives 3, and 300
/// (44 as a byte) gives 1.
/// Why: `PerformCensus` for purpose 1 computes units * `GetCellWorkforcePercent`, levels
/// `(unsigned char)(int)GetCellEQ / 50.1 + 1` and adds to the slots (wealth << 4) + 0x2100 | level
/// and (wealth << 4) + 0x1001.
#[test]
fn a_residential_lot_counts_its_residents_and_workers_by_quality() {
    let workers = 0.6f32 * 100.0;
    assert_eq!(census(lot(2, 200), 1, 50, 120.0), [(0x1021, 100.0), (0x2123, workers), (0x3111, 5.0)]);
    assert_eq!(census(lot(2, 200), 1, 50, 300.0), [(0x1021, 100.0), (0x2121, workers), (0x3111, 5.0)]);
    assert_eq!(census(lot(2, 200), 1, 50, 255.0), [(0x1021, 100.0), (0x2124, workers), (0x3111, 5.0)]);
}

/// Behaviour: a lot without capacity, without a building, or of a purpose other than 1, 2, 3 and
/// 5 to 8 (here 4 and 9) is not counted.
/// Why: `PerformCensus` returns on a false `HasCapacity`, a zero building type, a purpose above 8,
/// and a purpose outside the 0x1ec mask other than 1.
#[test]
fn other_lots_are_not_counted() {
    let none = [(0x3111, 5.0)];
    assert_eq!(census(Lot { has_capacity: false, ..lot(1, 30) }, 2, 100, 0.0), none);
    assert_eq!(census(Lot { building: 0, ..lot(1, 30) }, 2, 100, 0.0), none);
    assert_eq!(census(lot(1, 30), 4, 100, 0.0), none);
    assert_eq!(census(lot(1, 30), 9, 100, 0.0), none);
}
