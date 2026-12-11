//! The mayor rating figures the city planning advisor publishes for the advice triggers, against
//! the original's `AdvisorCityPlanning::update_variables`: the city's rating and the lowest and
//! highest tract ratings with the place they were found.
use super::*;
use av_testkit::World;

/// An advisor system that keeps every global, and every local with its subject's location.
/// A local value: its name, its value and where its subject was placed.
type Local = (String, f64, Option<(f32, f32)>);

#[derive(Default)]
struct Recorder {
    globals: RefCell<Vec<(String, f64)>>,
    locals: RefCell<Vec<Local>>,
}
impl Object for Recorder {}
impl FakeAdvisorSystemInterface for Recorder {
    fn set_global_value(&self, name: &str, value: f64) -> bool {
        self.globals.borrow_mut().push((name.to_owned(), value));
        true
    }
    fn set_local_value(&self, name: &str, value: f64, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        let at = subject.map(|s| (s.get_location_x(), s.get_location_z()));
        self.locals.borrow_mut().push((name.to_owned(), value, at));
        true
    }
}

/// The city rating is 200; the lowest tract rating is -5 at (1, 2) and the highest 130 at (3, 4).
struct Aura;
impl Object for Aura {}
impl FakeAuraSimulatorInterface for Aura {
    fn get_mayor_rating(&self) -> i32 {
        200
    }
    fn get_max_mayor_rating(&self, at: &mut GridPoint<i32>) -> i32 {
        *at = GridPoint { x: 3, y: 4 };
        130
    }
    fn get_min_mayor_rating(&self, at: &mut GridPoint<i32>) -> i32 {
        *at = GridPoint { x: 1, y: 2 };
        -5
    }
}

/// Every demand figure is 0.
struct Demand;
impl Object for Demand {}
impl FakeDemandInterface for Demand {
    fn query_supply_value(&self) -> f32 {
        0.0
    }
    fn query_demand_value(&self) -> f32 {
        0.0
    }
    fn query_active_demand_value(&self) -> f32 {
        0.0
    }
    fn get_demand_cap(&self) -> Percentage {
        Percentage(0.0)
    }
}

struct Demands;
impl Object for Demands {}
impl FakeDemandSimulatorInterface for Demands {
    fn get_demand(&self, _kind: u32, _region: u32) -> Option<Rc<dyn DemandInterface>> {
        Some(Rc::new(Demand))
    }
    fn get_jobs_by_sensus(&self, _kind: u32) -> i64 {
        0
    }
    fn get_neutral_tax_rate(&self) -> f32 {
        0.0
    }
}

struct Seaports;
impl Object for Seaports {}
impl FakeSeaportDeveloperInterface for Seaports {
    fn city_has_sea(&self) -> bool {
        false
    }
}

struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_seaport_developer(&self) -> Option<Rc<dyn SeaportDeveloperInterface>> {
        Some(Rc::new(Seaports))
    }
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
    fn size_x(&self) -> f32 {
        1024.0
    }
    fn size_z(&self) -> f32 {
        1024.0
    }
}

struct Region;
impl Object for Region {}
impl FakeRegionalCityInterface for Region {
    fn get_population_by_type(&self, _kind: u32) -> i32 {
        0
    }
    fn get_extrapolated_population(&self, _kind: u32) -> i32 {
        0
    }
}

struct App;
impl Object for App {}
impl FakeApplicationInterface for App {
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        Some(Rc::new(Region))
    }
}

struct Dept;
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(1.0)
    }
}

struct Budget;
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_department_budget(&self, _id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        Some(Rc::new(Dept))
    }
}

struct Zones;
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_count(&self, _zone: i32) -> i32 {
        0
    }
}

struct Neighbors;
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_connections_of_type(
        &self,
        _kind: NeighborsSimulator_ConnectionType,
        _out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
    }
    fn get_connected_cities(&self, _out: &mut Vec<Rc<dyn RegionalCityInterface>>, _all: bool) {}
    fn get_adjacent_cities(&self, _out: &mut Vec<Rc<dyn RegionalCityInterface>>, _all: bool) {}
    fn get_all_connected_cities(&self, _out: &mut Vec<Rc<dyn RegionalCityInterface>>, _all: bool) {}
}

struct Terrain;
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {}
impl FakeTerrainInterface for Terrain {
    fn number_of_water_vertices(&self) -> i32 {
        0
    }
}

/// Behaviour: the city planning advisor first publishes the city's mayor rating, then the lowest
/// tract rating as `l_mayor_rating_l` on a subject placed at its tract, then the highest as
/// `l_mayor_rating_h` on a subject at its tract. Each rating is read as a signed byte, so 200 is
/// published as -56 and 130 as -126.
/// Why: the original calls the aura simulator's `GetMayorRating` (slot 0x40) for `ga_mayor_rating`,
/// then `GetMinMayorRating` (slot 0x50) for `l_mayor_rating_l` and `GetMaxMayorRating` (slot 0x48)
/// for `l_mayor_rating_h`, each time creating a new advice subject and calling `SetLocation(x, z)`
/// with the point the rating call filled; the result is kept as a `signed char` and converted to
/// float before the double.
#[test]
fn the_rating_and_its_lowest_and_highest_tracts_are_published() {
    let rec = Rc::new(Recorder::default());
    let _w = World::builder()
        .classes(crate::CLASSES)
        .advisor_system(rec.clone())
        .aura_sim(Rc::new(Aura))
        .demand_sim(Rc::new(Demands))
        .city(Rc::new(City))
        .sc4(Rc::new(App))
        .budget_sim(Rc::new(Budget))
        .zone_manager(Rc::new(Zones))
        .neighbors_sim(Rc::new(Neighbors))
        .terrain(Rc::new(Terrain))
        .build();
    AdvisorCityPlanning::new().update_variables();
    assert_eq!(rec.globals.borrow()[0], ("ga_mayor_rating".to_owned(), -56.0));
    assert_eq!(
        *rec.locals.borrow(),
        [
            ("l_mayor_rating_l".to_owned(), -5.0, Some((1.0, 2.0))),
            ("l_mayor_rating_h".to_owned(), -126.0, Some((3.0, 4.0))),
        ]
    );
}
