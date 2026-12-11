//! Behaviour of the landfill gas recovery ordinance: income from the landfill developer's capacity,
//! the conditions (landfill in use and a landfill gas plant), the cached service handles and Simulate.
use super::*;
use av_testkit::api::{FakeLandfillDeveloperInterface, FakePowerSimulatorInterface};
use av_testkit::{FakeSimulator, World};
use std::cell::Cell;

/// A landfill developer that reports fixed usage figures and counts the queries.
#[derive(Default)]
struct Landfill {
    used: Cell<u32>,
    total: Cell<u32>,
    queries: Cell<u32>,
}
impl framework::Object for Landfill {}
impl FakeLandfillDeveloperInterface for Landfill {
    fn get_landfill_usage(&self, used: &mut u32, total: &mut u32) {
        self.queries.set(self.queries.get() + 1);
        *used = self.used.get();
        *total = self.total.get();
    }
}

/// A power simulator that reports a plant count per power source type.
#[derive(Default)]
struct Power {
    plants_of_type_3: Cell<i32>,
    asked: Cell<Option<u32>>,
}
impl framework::Object for Power {}
impl FakePowerSimulatorInterface for Power {
    fn get_power_plant_count_by_type(&self, t: PowerSimulator_PowerSourceType) -> i32 {
        self.asked.set(Some(t.0));
        if t.0 == LANDFILL_GAS_POWER_SOURCE_TYPE { self.plants_of_type_3.get() } else { 99 }
    }
}

struct Rig {
    _w: World,
    landfill: Rc<Landfill>,
    power: Rc<Power>,
}

/// A world in `year` with a landfill of the given used and total capacity and `plants` landfill gas plants.
fn rig(year: i32, used: u32, total: u32, plants: i32) -> Rig {
    let landfill = Rc::new(Landfill::default());
    landfill.used.set(used);
    landfill.total.set(total);
    let power = Rc::new(Power::default());
    power.plants_of_type_3.set(plants);
    let w = World::builder()
        .no_resources()
        .simulator(FakeSimulator::new().with_year(year).rc())
        .landfill_developer(landfill.clone())
        .power_sim(power.clone())
        .build();
    Rig { _w: w, landfill, power }
}

/// An enabled ordinance available from 1950.
fn ordinance() -> Rc<OrdinanceLandfillGasRecovery> {
    let o = OrdinanceLandfillGasRecovery::new();
    o.base.put_enabled(true);
    o.base.put_year_first_available(1950);
    o
}

/// Behaviour: the ordinance reports its own class id.
/// Why: the original's `GetCLSID` returns 0x22f6e80c.
#[test]
fn class_id_is_the_gas_recovery_id() {
    let o = OrdinanceLandfillGasRecovery::new();
    assert_eq!(Serializable::get_gzclsid(&*o), 0x22f6_e80c);
}

/// Behaviour: a new ordinance holds neither service handle.
/// Why: the constructor zeroes both cached pointers; Init fills them.
#[test]
fn new_ordinance_holds_no_service() {
    let o = OrdinanceLandfillGasRecovery::new();
    assert!(o.landfill_developer.borrow().is_none());
    assert!(o.power_sim.borrow().is_none());
}

/// Behaviour: Init caches the landfill developer and power simulator and enables the ordinance; Shutdown drops both and disables it.
/// Why: the original's Init stores both services before running the base Init, and Shutdown releases them before the base Shutdown.
#[test]
fn init_caches_and_shutdown_drops_the_services() {
    let _r = rig(2000, 0, 0, 0);
    let o = OrdinanceLandfillGasRecovery::new();
    assert!(Ordinance::init(&*o));
    assert!(o.landfill_developer.borrow().is_some());
    assert!(o.power_sim.borrow().is_some());
    assert!(Ordinance::is_enabled(&*o));
    assert!(Ordinance::shutdown(&*o));
    assert!(o.landfill_developer.borrow().is_none());
    assert!(o.power_sim.borrow().is_none());
    assert!(!Ordinance::is_enabled(&*o));
}

/// Behaviour: the monthly income is the landfill's total capacity times the factor plus the constant, truncated toward zero.
/// Why: the original reads the second output of `GetLandfillUsage` (the total capacity) and computes `(float)constant + (float)total * factor`, converted to an integer.
#[test]
fn monthly_income_scales_with_landfill_capacity() {
    let r = rig(2000, 300, 1_000, 1);
    let o = ordinance();
    o.base.put_monthly_constant_income(50);
    o.base.put_monthly_income_factor(0.25);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), 300);
    r.landfill.total.set(4_003);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), 1_050, "50 + 1000.75 truncates");
    o.base.put_monthly_constant_income(-100);
    r.landfill.total.set(10);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), -97, "-97.5 truncates toward zero");
}

/// Behaviour: the income ignores how much garbage is in the landfill.
/// Why: only the second output of `GetLandfillUsage` enters the formula.
#[test]
fn monthly_income_ignores_the_used_amount() {
    let r = rig(2000, 0, 800, 1);
    let o = ordinance();
    o.base.put_monthly_income_factor(1.0);
    let empty = Ordinance::get_current_monthly_income(&*o);
    r.landfill.used.set(800);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), empty);
    assert_eq!(empty, 800);
}

/// Behaviour: with no landfill capacity the income is the constant.
/// Why: zero times the factor adds nothing.
#[test]
fn monthly_income_without_landfill_is_the_constant() {
    let _r = rig(2000, 0, 0, 0);
    let o = ordinance();
    o.base.put_monthly_constant_income(-250);
    o.base.put_monthly_income_factor(5.0);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), -250);
}

/// Behaviour: asking for the income before Init initialises the ordinance first.
/// Why: the original calls its own Init when the landfill developer pointer is still null.
#[test]
fn monthly_income_initialises_on_demand() {
    let r = rig(2000, 0, 40, 0);
    let o = OrdinanceLandfillGasRecovery::new();
    o.base.put_monthly_income_factor(2.0);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), 80);
    assert!(o.landfill_developer.borrow().is_some());
    assert!(o.base.initialized() && Ordinance::is_enabled(&*o));
    assert_eq!(r.landfill.queries.get(), 1);
}

/// Behaviour: a month of simulation stores the current income as the adjusted income.
/// Why: the subclass Simulate forces the adjusted income to `GetCurrentMonthlyIncome`.
#[test]
fn simulate_stores_the_landfill_income() {
    let _r = rig(2000, 0, 200, 1);
    let o = ordinance();
    o.base.put_monthly_constant_income(10);
    o.base.put_monthly_income_factor(0.5);
    o.base.put_monthly_adjusted_income(-1);
    assert!(Ordinance::simulate(&*o));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), 110);
}

/// Behaviour: the conditions pass with landfill capacity, a landfill gas plant and the year reached.
/// Why: the original checks the capacity is non-zero, counts power source type 3 and then defers to the base year check.
#[test]
fn conditions_pass_with_landfill_and_gas_plant() {
    let r = rig(2000, 0, 500, 2);
    let o = ordinance();
    assert!(Ordinance::check_conditions(&*o));
    assert_eq!(r.power.asked.get(), Some(LANDFILL_GAS_POWER_SOURCE_TYPE));
}

/// Behaviour: no landfill capacity fails the conditions without asking the power simulator.
/// Why: the original returns false on a zero capacity before counting plants.
#[test]
fn conditions_fail_without_landfill() {
    let r = rig(2000, 0, 0, 5);
    let o = ordinance();
    assert!(!Ordinance::check_conditions(&*o));
    assert_eq!(r.power.asked.get(), None);
}

/// Behaviour: no landfill gas plant fails the conditions, whatever other plants exist.
/// Why: the original requires a positive count of power source type 3.
#[test]
fn conditions_fail_without_a_gas_plant() {
    for plants in [0, -1] {
        let _r = rig(2000, 0, 500, plants);
        let o = ordinance();
        assert!(!Ordinance::check_conditions(&*o), "{plants} plants");
    }
}

/// Behaviour: the base checks still apply: an initialised ordinance that was disabled, or one whose first year is still ahead, fails.
/// Why: after its own checks the original returns `OrdinanceSimple::CheckConditions`. The ordinance is
/// initialised first because a check with no cached services runs Init, which enables it again.
#[test]
fn conditions_defer_to_the_base_checks() {
    {
        let _r = rig(1949, 0, 500, 1);
        assert!(!Ordinance::check_conditions(&*ordinance()), "too early");
    }
    {
        let _r = rig(1950, 0, 500, 1);
        assert!(Ordinance::check_conditions(&*ordinance()), "first year");
    }
    {
        let _r = rig(2000, 0, 500, 1);
        let o = ordinance();
        assert!(Ordinance::init(&*o));
        o.base.put_enabled(false);
        assert!(!Ordinance::check_conditions(&*o), "disabled after init");
    }
}

/// Behaviour: checking the conditions before Init initialises the ordinance, which also enables it.
/// Why: the original calls Init when either cached pointer is null; Init enables the ordinance, so the base check then passes.
#[test]
fn conditions_initialise_on_demand() {
    let _r = rig(2000, 0, 500, 1);
    let o = OrdinanceLandfillGasRecovery::new();
    o.base.put_year_first_available(1900);
    assert!(Ordinance::check_conditions(&*o));
    assert!(o.power_sim.borrow().is_some() && o.landfill_developer.borrow().is_some());
}
