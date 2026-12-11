//! Shared fixtures of the airport and seaport developer tests: a port type with growth rules, port
//! lots on fake lots, and fakes of the budget line item, the department budget, the traffic
//! simulator and the city.
use super::*;
use crate::port_developer::{PortGrowthRule, PortTypeConfig};
use av_testkit::FakeAdvisorSystem;
use av_testkit::api::{
    FakeCityInterface, FakeDepartmentBudgetInterface, FakeLineItemInterface, FakeLotInterface,
    FakeTrafficSimulatorInterface,
};
use std::collections::HashMap;

/// Budget line item with settable current and full expenses.
#[derive(Default)]
pub(crate) struct Line {
    pub full: Cell<i64>,
    pub current: Cell<i64>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn get_full_expenses(&self) -> i64 {
        self.full.get()
    }
    fn get_current_expenses(&self) -> i64 {
        self.current.get()
    }
    fn set_full_expenses(&self, v: i64) {
        self.full.set(v);
    }
}

/// Department budget holding line items by id.
#[derive(Default)]
pub(crate) struct Dept {
    pub lines: RefCell<HashMap<u32, Rc<Line>>>,
}
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        self.lines.borrow().get(&id).map(|l| l.clone() as Rc<dyn LineItemInterface>)
    }
}

/// A lot known only by its address.
pub(crate) struct TestLot;
impl Object for TestLot {}
impl FakeLotInterface for TestLot {}

/// Traffic simulator: two count vectors (by request id) and the subnetworks each lot serves.
#[derive(Default)]
pub(crate) struct Traffic {
    pub count_a: Vec<u32>,
    pub count_b: Vec<u32>,
    pub subnets: RefCell<Vec<(*const (), Vec<u32>)>>,
}
impl Object for Traffic {}
impl FakeTrafficSimulatorInterface for Traffic {
    fn get_occupant_count_for_all_subnetworks(&self, value: u32, out: &mut Vec<u32>) {
        out.extend(if value == SUBNET_COUNT_A { &self.count_a } else { &self.count_b });
    }
    fn get_subnetworks_for_lot(&self, lot: Option<&Rc<dyn LotInterface>>, out: &mut Vec<u32>) -> bool {
        let key = Rc::as_ptr(lot.unwrap()).cast::<()>();
        if let Some((_, ids)) = self.subnets.borrow().iter().find(|(k, _)| *k == key) {
            out.extend(ids);
        }
        true
    }
}

/// City handing out the fake traffic simulator and advisor system.
pub(crate) struct City {
    pub traffic: Rc<Traffic>,
    pub advisor: Rc<FakeAdvisorSystem>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        Some(self.traffic.clone())
    }
    fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
        Some(self.advisor.clone())
    }
}

/// An airport developer wired to a department budget with line item 1 and one port type.
pub(crate) struct Rig {
    pub dev: Rc<AirportDeveloper>,
    pub line: Rc<Line>,
    pub cfg: Rc<PortTypeConfig>,
    pub advisor: Rc<FakeAdvisorSystem>,
}

/// A rule of a port type: (cost, trips).
pub(crate) type Rule = (i64, u32);

pub(crate) fn config(size: u32, index: i32, rules: &[Rule]) -> Rc<PortTypeConfig> {
    Rc::new(PortTypeConfig {
        index,
        size,
        rule_count: u32::try_from(rules.len()).unwrap(),
        rules: rules
            .iter()
            .enumerate()
            .map(|(i, &(cost, trips))| PortGrowthRule {
                index: u32::try_from(i).unwrap(),
                lot_configuration_id: 0x100 + u32::try_from(i).unwrap(),
                cost,
                trips,
                upgrade_cost: 1000 * i64::try_from(i + 1).unwrap(),
            })
            .collect(),
        ..PortTypeConfig::default()
    })
}

/// A developer with one type of the given size and rules (type index 0) and line item 1 with the
/// given current and full expenses.
pub(crate) fn rig(size: u32, rules: &[Rule], current: i64, full: i64) -> Rig {
    let dev = AirportDeveloper::new();
    let cfg = config(size, 0, rules);
    dev.base.configs.borrow_mut().push(cfg.clone());
    let line = Rc::new(Line::default());
    line.current.set(current);
    line.full.set(full);
    let dept = Rc::new(Dept::default());
    dept.lines.borrow_mut().insert(1, line.clone());
    *dev.budget.department.borrow_mut() = Some(dept);
    let advisor = FakeAdvisorSystem::rc();
    let traffic = Rc::new(Traffic::default());
    *dev.base.city.borrow_mut() = Some(Rc::new(City { traffic, advisor: advisor.clone() }));
    Rig { dev, line, cfg, advisor }
}

/// Adds a port lot of the rig's type at `stage` with `trips` and returns it with its fake lot.
pub(crate) fn add_lot(r: &Rig, stage: u32, trips: i32) -> (PortLotRef, Rc<dyn LotInterface>) {
    add_lot_of(&r.dev.base, &r.cfg, stage, trips)
}

pub(crate) fn add_lot_of(
    base: &PortDeveloperImpl,
    cfg: &Rc<PortTypeConfig>,
    stage: u32,
    trips: i32,
) -> (PortLotRef, Rc<dyn LotInterface>) {
    let lot: Rc<dyn LotInterface> = Rc::new(TestLot);
    let mut pl = PortLot::default();
    pl.stage = stage;
    pl.trips = trips;
    pl.config = Some(cfg.clone() as Rc<dyn PortTypeConfigView>);
    *pl.lot.borrow_mut() = Some(lot.clone());
    let pl = Rc::new(RefCell::new(pl));
    base.lots.borrow_mut().push(pl.clone());
    (pl, lot)
}

/// Replaces the traffic simulator of the rig's city.
pub(crate) fn set_traffic(r: &Rig, traffic: Traffic) {
    *r.dev.base.city.borrow_mut() = Some(Rc::new(City { traffic: Rc::new(traffic), advisor: r.advisor.clone() }));
}

/// The advisor events pushed so far.
pub(crate) fn events(r: &Rig) -> Vec<i32> {
    r.advisor.events.borrow().iter().map(|(e, _)| *e).collect()
}
