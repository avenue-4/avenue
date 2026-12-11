//! `ExportDemand`: which developers export their unmet demand to the connected cities, in which
//! city order, how much each city takes, and the monthly export histories. Expected values worked
//! out by hand from the original's `DemandSimulator::ExportDemand` (cities sorted ascending by
//! three times their tax rate, as its `CompareCitiesForExport` sort does).
use super::*;
use ::av_lib::demand::Demand;
use ::av_networks::fakes::{FakeApplicationInterface, Val};
use av_iface::prelude::{Ctx, ctx, enter};
use av_iface::{ApplicationInterface, DateInterface, HistoryWarehouseInterface, SimulatorInterface};
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeHistoryWarehouseInterface,
    FakeRegionalCityInterface, FakeSimulatorInterface,
};
use std::collections::BTreeMap;

const TODAY: u32 = 5000;

type Log = Rc<RefCell<Vec<String>>>;

/// A neighbour city with a tax rate and an allowable extrapolation per demand id; logs what it is
/// asked and given.
struct City {
    name: &'static str,
    tax: f32,
    allowable: Vec<(u32, i32)>,
    log: Log,
}
impl Object for City {}
impl FakeRegionalCityInterface for City {
    fn get_position(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (0, 0);
    }
    fn get_city_size(&self, w: &mut i32, h: &mut i32) {
        (*w, *h) = (1, 1);
    }
    fn get_tax_rate(&self, _: u32) -> f32 {
        self.tax
    }
    fn get_allowable_extrapolation(&self, id: u32) -> i32 {
        self.log.borrow_mut().push(format!("{} asked {id:#x}", self.name));
        self.allowable.iter().find(|a| a.0 == id).map_or(0, |a| a.1)
    }
    fn extrapolate_growth(&self, id: u32, amount: f32) {
        self.log.borrow_mut().push(format!("{} grows {id:#x} by {amount}", self.name));
    }
}

/// A developer of `kind` (1, 2 or 3) for demand id `id` whose source demand is `source`.
struct Developer {
    kind: i32,
    id: i32,
    source: Rc<dyn DemandInterface>,
}
impl Object for Developer {}
impl FakeGrowthDeveloperInterface for Developer {
    fn get_type(&self) -> i32 {
        self.kind
    }
    fn get_sub_type(&self) -> i32 {
        self.id
    }
    fn get_source_demand(&self) -> Option<Rc<dyn DemandInterface>> {
        Some(self.source.clone())
    }
}

/// The developers by id, and the day of each id's last successful build.
struct Bds(BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>>, Vec<(u32, i32)>);
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_developers(&self) -> BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>> {
        self.0.clone()
    }
    fn get_day_of_last_successful_build(&self, t: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        self.1.iter().find(|d| d.0 == t.0).map_or(0, |d| d.1)
    }
}

struct Clock;
impl Object for Clock {}
impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(framework::date::SharedDate::new_rc(TODAY))
    }
}

struct History(Rc<RefCell<Vec<(u32, i32)>>>);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, value: i32) {
        self.0.borrow_mut().push((key, value));
    }
}

/// A demand with `demand` wanted and `supply` supplied.
fn source(demand: f32, supply: f32) -> Rc<dyn DemandInterface> {
    let d = Demand::gzcom_create();
    d.set_demand_value(demand);
    d.set_supply_value(supply);
    d
}

/// The export of `developers` ((kind, id, demand, supply, last build day)) to the cities X (tax 9),
/// Y (tax 7) and Z (tax 8) with their `allowable` extrapolations. Returns the city log, the new
/// supply of each export demand (id + 0x10000) and the recorded histories.
fn export(
    developers: &[(i32, u32, f32, f32, i32)],
    allowable: [&[(u32, i32)]; 3],
) -> (Vec<String>, Vec<f32>, Vec<(u32, i32)>) {
    let _guard = enter(Rc::new(Ctx::new()));
    let log: Log = Rc::default();
    let t = DemandSimulator::new();
    let mut exports = Vec::new();
    let mut by_id: BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>> = BTreeMap::new();
    let mut builds = Vec::new();
    for &(kind, id, demand, supply, last) in developers {
        let d = Demand::gzcom_create();
        DemandInterface::set_id(&*d, id + 0x1_0000);
        *d.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
        t.add_demand_to_simulator(Some(d.clone() as Rc<dyn DemandInterface>));
        exports.push(d);
        let developer = Developer { kind, id: id.cast_signed(), source: source(demand, supply) };
        by_id.insert(id, Rc::new(developer));
        builds.push((id, last));
    }
    *t.building_development_sim.borrow_mut() = Some(Rc::new(Bds(by_id, builds)));
    let city = |name, tax, allowable: &[(u32, i32)]| -> Rc<dyn RegionalCityInterface> {
        Rc::new(City { name, tax, allowable: allowable.to_vec(), log: log.clone() })
    };
    *t.connected_cities.borrow_mut() =
        vec![city("X", 9.0, allowable[0]), city("Y", 7.0, allowable[1]), city("Z", 8.0, allowable[2])];
    let app = FakeApplicationInterface::new("app");
    app.ret("GetRegionalCity", Val::obj(city("own", 0.0, &[])));
    ctx().set_app(Some(app as Rc<dyn ApplicationInterface>));
    ctx().set_simulator(Some(Rc::new(Clock) as Rc<dyn SimulatorInterface>));
    let histories = Rc::default();
    ctx().set_history_warehouse(Some(Rc::new(History(Rc::clone(&histories))) as Rc<dyn HistoryWarehouseInterface>));

    t.export_demand();

    let supplies = exports.iter().map(|d| d.query_new_supply()).collect();
    let log = log.borrow().clone();
    let histories = histories.borrow().clone();
    (log, supplies, histories)
}

/// Behaviour: an industrial developer (kind 3) for 0x2010 that last built 66 days ago, wanting 250
/// over its supply, offers it to the cities from the lowest tax: Y takes all it allows (100), Z
/// allows 2000, capped at 1000, so it takes the 150 left; then less than 10 is left and X is not
/// asked. The export demand 0x12010 gets 250 of supply and the third history (kind 3) records 250.
/// Why: `ExportDemand` sorts the connected cities by tax rate * 3 ascending, caps each allowable
/// extrapolation at 1000, gives min(allowable, left) and stops once less than 10 is left; it
/// records the three kinds' totals under 0xaa772f1d, 0x6a774f64 and 0xca774f69.
#[test]
fn unmet_demand_goes_to_the_cheapest_cities_first() {
    let (log, supplies, histories) =
        export(&[(3, 0x2010, 250.0, 0.0, 4934)], [&[(0x2010, 50)], &[(0x2010, 100)], &[(0x2010, 2000)]]);
    assert_eq!(log, ["Y asked 0x2010", "Y grows 0x2010 by 100", "Z asked 0x2010", "Z grows 0x2010 by 150"]);
    assert_eq!(supplies, [250.0]);
    assert_eq!(histories, [(0xaa77_2f1d, 0), (0x6a77_4f64, 0), (0xca77_4f69, 250)]);
}

/// Behaviour: a city that allows 9 or less is skipped without changing what is left, and a
/// fractional amount left is given truncated: 15.5 left gives Z 15, and the 0.5 that remains ends
/// the walk. The kind-1 total goes to the first history.
/// Why: `ExportDemand` gives `(int)left` when the allowable amount exceeds it and only exports
/// amounts above 9.
#[test]
fn small_offers_are_skipped_and_the_rest_is_truncated() {
    let (log, supplies, histories) = export(&[(1, 0x2020, 20.5, 5.0, 100)], [&[], &[(0x2020, 9)], &[(0x2020, 1000)]]);
    assert_eq!(log, ["Y asked 0x2020", "Z asked 0x2020", "Z grows 0x2020 by 15"]);
    assert_eq!(supplies, [15.0]);
    assert_eq!(histories, [(0xaa77_2f1d, 15), (0x6a77_4f64, 0), (0xca77_4f69, 0)]);
}

/// Behaviour: a developer that built 65 days ago, one that built today or later, and one with less
/// than 10 of unmet demand export nothing; the histories still record zeros.
/// Why: `ExportDemand` needs today to be after the last build by at least 66 days and the demand to
/// exceed the supply by at least 10.
#[test]
fn recent_builders_and_small_demands_do_not_export() {
    let all = &[(0x2010, 1000), (0x2020, 1000), (0x2030, 1000)][..];
    let developers = [(2, 0x2010, 500.0, 0.0, 4935), (2, 0x2020, 500.0, 0.0, 5001), (2, 0x2030, 109.5, 100.0, 0)];
    let (log, supplies, histories) = export(&developers, [all, all, all]);
    assert!(log.is_empty(), "{log:?}");
    assert_eq!(supplies, [0.0, 0.0, 0.0]);
    assert_eq!(histories, [(0xaa77_2f1d, 0), (0x6a77_4f64, 0), (0xca77_4f69, 0)]);
}
