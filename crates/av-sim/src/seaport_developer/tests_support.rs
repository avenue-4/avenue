//! Shared fixtures of the seaport developer tests: lots with a bounding rectangle and a property
//! holder, a traffic simulator that answers per property holder, and a seaport wired to a budget.
use super::*;
use crate::airport_developer::tests_support::{Dept, Line, Rule, add_lot_of, config};
use crate::port_developer::PortTypeConfig;
use ::av_lib::property::PropertyHolder;
use av_testkit::FakeAdvisorSystem;
use av_testkit::api::{FakeCityInterface, FakeLotInterface, FakeTrafficSimulatorInterface};
use std::collections::HashMap;

/// A lot with a bounding rectangle and a property holder that identifies it to the traffic simulator.
pub(crate) struct SeaLot {
    pub rect: GridRect<i32>,
    pub holder: Rc<dyn PropertyHolderInterface>,
}
impl Object for SeaLot {}
impl FakeLotInterface for SeaLot {
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect;
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
}

/// Traffic that arrived per property holder, and the kinds the seaport asked for.
#[derive(Default)]
pub(crate) struct SeaTraffic {
    pub arrived: RefCell<HashMap<*const (), i32>>,
    pub asked: RefCell<Vec<u32>>,
}
impl Object for SeaTraffic {}
impl FakeTrafficSimulatorInterface for SeaTraffic {
    fn get_traffic_arrived(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, value: u32) -> i32 {
        self.asked.borrow_mut().push(value);
        let key = Rc::as_ptr(holder.unwrap()).cast::<()>();
        self.arrived.borrow().get(&key).copied().unwrap_or(0)
    }
}

pub(crate) struct SeaCity {
    pub traffic: Rc<SeaTraffic>,
    pub advisor: Rc<FakeAdvisorSystem>,
}
impl Object for SeaCity {}
impl FakeCityInterface for SeaCity {
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        Some(self.traffic.clone())
    }
    fn get_advisor_system(&self) -> Option<Rc<dyn AdvisorSystemInterface>> {
        Some(self.advisor.clone())
    }
}

pub(crate) struct SeaRig {
    pub dev: Rc<SeaportDeveloper>,
    pub line: Rc<Line>,
    pub cfg: Rc<PortTypeConfig>,
    pub traffic: Rc<SeaTraffic>,
    pub advisor: Rc<FakeAdvisorSystem>,
}

/// A seaport with one port type (size 1, type index 0), line item 1 with the given expenses and a
/// city whose traffic simulator and advisor system are fakes.
pub(crate) fn sea_rig(rules: &[Rule], current: i64, full: i64) -> SeaRig {
    let dev = SeaportDeveloper::new();
    let cfg = config(1, 0, rules);
    dev.base.configs.borrow_mut().push(cfg.clone());
    let line = Rc::new(Line::default());
    line.current.set(current);
    line.full.set(full);
    let dept = Rc::new(Dept::default());
    dept.lines.borrow_mut().insert(1, line.clone());
    *dev.budget.department.borrow_mut() = Some(dept);
    let traffic = Rc::new(SeaTraffic::default());
    let advisor = FakeAdvisorSystem::rc();
    *dev.base.city.borrow_mut() = Some(Rc::new(SeaCity { traffic: traffic.clone(), advisor: advisor.clone() }));
    SeaRig { dev, line, cfg, traffic, advisor }
}

/// Adds a port lot at `stage` on a lot with the given inclusive rectangle and `arrived` trips.
pub(crate) fn sea_lot(
    r: &SeaRig,
    stage: u32,
    rect: (i32, i32, i32, i32),
    arrived: i32,
) -> (PortLotRef, Rc<dyn LotInterface>) {
    let holder = PropertyHolder::new().into_rc();
    r.traffic.arrived.borrow_mut().insert(Rc::as_ptr(&holder).cast::<()>(), arrived);
    let lot: Rc<dyn LotInterface> =
        Rc::new(SeaLot { rect: GridRect { x1: rect.0, y1: rect.1, x2: rect.2, y2: rect.3 }, holder });
    let (pl, _) = add_lot_of(&r.dev.base, &r.cfg, stage, 0);
    *pl.borrow().lot.borrow_mut() = Some(lot.clone());
    (pl, lot)
}

pub(crate) fn sea_config(size: u32, index: i32, rules: &[Rule]) -> Rc<PortTypeConfig> {
    config(size, index, rules)
}
