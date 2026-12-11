//! The globals the utility advisor publishes for the advice triggers, against the original's
//! `AdvisorUtility::update_variables`: which simulator figure feeds each name, in which order,
//! and how each number becomes the double the scripts read.
use super::*;
use av_testkit::World;
use av_testkit::advisors::FakeAdvisorSystem;

struct Power;
impl Object for Power {}
impl FakePowerSimulatorInterface for Power {
    fn get_funding_percent(&self) -> Percentage {
        Percentage(0.33)
    }
    fn get_monthly_production(&self) -> i32 {
        101
    }
    fn get_monthly_consumption(&self) -> i32 {
        102
    }
    fn get_overworked_power_plant_count(&self) -> i32 {
        103
    }
    fn get_unpowered_consumer_count(&self) -> i32 {
        104
    }
    fn is_on_strike(&self) -> bool {
        true
    }
    fn get_chance_of_strike(&self) -> f32 {
        0.25
    }
    fn get_power_plant_count(&self) -> i32 {
        0
    }
    fn get_power_plant_count_by_type(&self, _kind: PowerSimulator_PowerSourceType) -> i32 {
        0
    }
    fn get_aged_power_plant_count(&self) -> i32 {
        0
    }
    fn get_power_pole_count(&self) -> i32 {
        0
    }
    fn find_power_plants(
        &self,
        _a: &mut Option<Rc<dyn OccupantInterface>>,
        _b: &mut Percentage,
        _c: &mut Option<Rc<dyn OccupantInterface>>,
        _d: &mut i32,
    ) {
    }
}

struct Plumbing;
impl Object for Plumbing {}
impl FakePlumbingSimulatorInterface for Plumbing {
    fn get_water_production_capacity(&self) -> i32 {
        201
    }
    fn get_water_consumed(&self) -> i32 {
        202
    }
    fn get_num_water_sources(&self) -> i32 {
        0
    }
    fn get_num_polluted_water_sources(&self) -> i32 {
        0
    }
    fn get_num_pipes(&self) -> i32 {
        0
    }
    fn get_num_distressed_pipes(&self) -> i32 {
        0
    }
    fn get_num_burst_pipes(&self) -> i32 {
        0
    }
    fn get_num_watered_buildings(&self) -> i32 {
        0
    }
    fn get_num_unwatered_buildings(&self) -> i32 {
        0
    }
    fn find_water_buildings(
        &self,
        _a: &mut Option<Rc<dyn OccupantInterface>>,
        _b: &mut Percentage,
        _c: &mut Option<Rc<dyn OccupantInterface>>,
        _d: &mut i32,
    ) {
    }
}

struct Pollution;
impl Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn get_monthly_incinerator_capacity(&self) -> i32 {
        -1
    }
    fn get_monthly_waste_to_energy_capacity(&self) -> i32 {
        9
    }
    fn get_recycling_center_effect(&self) -> Percentage {
        Percentage(0.4)
    }
    fn get_average_air_value(&self) -> i32 {
        55
    }
    fn get_average_water_value(&self) -> i32 {
        -3
    }
    fn get_average_garbage_value(&self) -> i32 {
        16_777_217
    }
    fn get_total_garbage_uncollected(&self) -> i32 {
        301
    }
    fn get_garbage_produced_prev_month(&self) -> u64 {
        u64::MAX
    }
    fn get_garbage_recycled_prev_month(&self) -> u64 {
        402
    }
    fn get_garbage_converted_to_energy_prev_month(&self) -> u64 {
        403
    }
    fn get_garbage_landfilled_prev_month(&self) -> u64 {
        404
    }
    fn get_worst_air_tract(&self, _x: &mut i32, _z: &mut i32, _v: &mut i32) {}
    fn get_worst_water_tract(&self, _x: &mut i32, _z: &mut i32, _v: &mut i32) {}
    fn get_worst_garbage_tract(&self, _x: &mut i32, _z: &mut i32, _v: &mut i32) {}
    fn get_incinerator_count(&self) -> i32 {
        0
    }
    fn get_waste_to_energy_building_count(&self) -> i32 {
        0
    }
    fn get_water_treatment_plant_count(&self) -> i32 {
        0
    }
    fn get_recycling_center_count(&self) -> i32 {
        0
    }
}

/// The landfills hold more than their capacity: 150 used of 100.
struct Landfills;
impl Object for Landfills {}
impl FakeLandfillDeveloperInterface for Landfills {
    fn get_landfill_usage(&self, used: &mut u32, total: &mut u32) {
        *used = 150;
        *total = 100;
    }
}

/// The region's trade: kind k imports 10k + 1 and exports 10k + 2.
struct Trade;
impl Object for Trade {}
impl FakeRegionalCityInterface for Trade {
    fn get_imported(&self, kind: i32) -> f64 {
        f64::from(10 * kind + 1)
    }
    fn get_exported(&self, kind: i32) -> f64 {
        f64::from(10 * kind + 2)
    }
}

struct App;
impl Object for App {}
impl FakeApplicationInterface for App {
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        Some(Rc::new(Trade))
    }
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        None
    }
}

struct Dept(f32);
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.0)
    }
}

/// The water department is at 50%, the pollution department at 80%.
struct Budget;
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        match id {
            0xaa40_14b4 => Some(Rc::new(Dept(0.5))),
            0x6a42_a8f5 => Some(Rc::new(Dept(0.8))),
            _ => None,
        }
    }
}

/// A 64 x 64 cell city without a history warehouse.
struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_history_warehouse(&self) -> Option<Rc<dyn HistoryWarehouseInterface>> {
        None
    }
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
}

/// No deals, no connections.
struct Neighbors;
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn find_deals_of_type(&self, _kind: NeighborsSimulator_DealType, _out: &mut Vec<Rc<dyn NeighborDealInterface>>) {}
    fn get_all_connections(&self, _out: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {}
    fn propose_deals(&self, _out: &mut Vec<Rc<dyn NeighborDealInterface>>, _mark_dirty: bool) -> bool {
        true
    }
}

/// Behaviour: the utility advisor publishes, in this order, the power funding, production,
/// consumption, import, export, overworked plants, unpowered buildings, strike and strike chance;
/// the water funding, production, consumption, import and export; the pollution funding, the daily
/// incinerator and waste-to-energy capacity (monthly * 30, unsigned), the recycling effect, the
/// three average pollutions (a negative one is 0, the rest go through a float), the uncollected
/// garbage, the landfill capacity and what is left of it (unsigned), and the garbage produced,
/// imported, exported, recycled, burned and landfilled. The garbage import reads the region's
/// export figure and the garbage export its import figure.
/// Why: the original's `update_variables` calls `SetGlobalValue` in that order. For power and water
/// it passes `GetImported(k)` to the import name and `GetExported(k)` to the export name, but for
/// garbage it calls `GetExported(3)` for `g_garbage_imported` and `GetImported(3)` for
/// `g_garbage_exported` (the regional city's vtable slots 0x1b0 and 0x1c0 are `GetExported` and
/// `GetImported`); the percentages are floats times 100 widened to double, the capacities unsigned
/// ints times 30, the averages `(float)v` when not negative, the landfill figures unsigned and the
/// garbage tonnages 64-bit values read as signed.
#[test]
fn utility_globals_follow_the_originals_order_and_sources() {
    let sys = FakeAdvisorSystem::rc();
    let _w = World::builder()
        .classes(crate::CLASSES)
        .advisor_system(sys.clone())
        .power_sim(Rc::new(Power))
        .plumbing_sim(Rc::new(Plumbing))
        .pollution_sim(Rc::new(Pollution))
        .landfill_developer(Rc::new(Landfills))
        .budget_sim(Rc::new(Budget))
        .city(Rc::new(City))
        .sc4(Rc::new(App))
        .neighbors_sim(Rc::new(Neighbors))
        .build();
    AdvisorUtility::new().update_variables();
    let want: [(&str, f64); 30] = [
        ("g_power_funding_p", f64::from(0.33f32 * 100.0f32)),
        ("g_power_production_capacity", 101.0),
        ("g_power_consumed", 102.0),
        ("g_power_imported", 11.0),
        ("g_power_exported", 12.0),
        ("g_overworked_power_plant_count", 103.0),
        ("g_unpowered_building_count", 104.0),
        ("g_power_strike", 1.0),
        ("g_power_strike_chance", 25.0),
        ("g_water_funding_p", 50.0),
        ("g_water_production_capacity", 201.0),
        ("g_water_consumed", 202.0),
        ("g_water_imported", 21.0),
        ("g_water_exported", 22.0),
        ("g_pollution_funding_p", f64::from(0.8f32 * 100.0f32)),
        ("g_incinerator_capacity_daily", 4_294_967_266.0),
        ("g_waste_to_energy_capacity_daily", 270.0),
        ("g_recycling_center_effect_p", f64::from(0.4f32 * 100.0f32)),
        ("ga_air_pollution", 55.0),
        ("ga_water_pollution", 0.0),
        ("ga_garbage_pollution", 16_777_216.0),
        ("g_uncollected_garbage", 301.0),
        ("g_landfill_capacity", 100.0),
        ("g_available_landfill_capacity", 4_294_967_246.0),
        ("g_garbage_produced", -1.0),
        ("g_garbage_imported", 32.0),
        ("g_garbage_exported", 31.0),
        ("g_garbage_recycled", 402.0),
        ("g_garbage_to_energy", 403.0),
        ("g_garbage_to_landfill", 404.0),
    ];
    let got = sys.globals.borrow().clone();
    assert!(got.len() > want.len(), "{got:?}");
    for ((gn, gv), (wn, wv)) in got.iter().zip(&want) {
        assert_eq!(gn, wn);
        assert_eq!(gv.to_bits(), wv.to_bits(), "{gn}: {gv} != {wv}");
    }
    // The occupant counts come next, as the original calls update_occupant_variables after them.
    assert_eq!(got[want.len()].0, "g_power_plant_count");
}
