//! Fire stations: tuning, efficiency, coverage, funding, dispatches and the end-of-cycle record.

use super::*;
use crate::police_simulator::PoliceSimulator;
use crate::police_simulator::tests_support::*;
use av_testkit::{Dat, Msg, World};

fn fire(s: &Setup) -> Rc<FireProtectionSimulator> {
    let f = FireProtectionSimulator::new();
    f.read_simulator_tunable_values();
    *f.base.city.borrow_mut() = Some(s.city.clone());
    *f.base.budget_sim.borrow_mut() = Some(s.budget.clone());
    *f.base.ms2.borrow_mut() = Some(s.world.ms2());
    f.base.put_budget_purpose(K_BUDGET_PURPOSE);
    f
}

/// The setup on the shipped archive; `None` (the test skips) when the game data is not installed.
fn shipped() -> Option<Setup> {
    let d = Dat::File("SimCity_1.dat");
    if !d.installed() {
        eprintln!("skip: needs the game data: SimCity_1.dat is not installed");
        return None;
    }
    Some(Setup::with(World::builder().resources(d).dat_readers()))
}

fn effect_station(value: i32, edge: i32, radius: f32) -> Rc<Station> {
    Station::at(40.0, 56.0)
        .i32_prop(PROP_STATION_EFFECT[0], value)
        .i32_prop(PROP_STATION_EFFECT[1], edge)
        .f32_prop(PROP_STATION_EFFECT[2], radius)
}

fn full(s: &Setup, st: &Rc<Station>) {
    s.budget.item(st, K_BUDGET_PURPOSE, 99, 1.0, 0);
}

/// Asserts bit-exact f32 equality: the expected literals are the exact f32 values the formulas produce.
fn exact(a: f32, b: f32) {
    assert_eq!(a.to_bits(), b.to_bits(), "{a} != {b}");
}

/// Behaviour: without the tuning exemplar fire protection sweeps the city in a 50-day cycle over 2-cell tracts; funding tops at 120%, strikes halve efficiency, end at 90% funding and last at most 60 days; a station without road access works at 80%. Why: these are the original's built-in constants.
#[test]
fn default_tunables() {
    let s = Setup::new();
    let f = fire(&s);
    assert_eq!((f.base.tract_size(), f.base.cycle_days(), f.max_strike_days.get()), (2, 50, 60));
    exact(f.max_funding.get().0, 1.2);
    exact(f.strike_efficiency.get(), 0.5);
    exact(f.strike_end_funding.get().0, 0.9);
    exact(f.no_road_efficiency.get(), 0.8);
}

/// Behaviour: the default efficiency curve is 100% at 100% funding and the strike curve runs from 20 to 100. Why: the original builds the curves from those points.
#[test]
fn default_curves() {
    let s = Setup::new();
    let f = fire(&s);
    exact(f.efficiency_curve.borrow().get_output_value(110.0), 105.0);
    exact(f.efficiency_curve.borrow().get_output_value(200.0), 110.0);
    exact(f.strike_curve.borrow().get_output_value(0.0), 20.0);
    exact(f.strike_curve.borrow().get_output_value(50.0), 60.0);
}

/// Behaviour: the shipped tuning gives 548 strike days, 20% efficiency on strike, 80% without road and 120% maximum funding. Why: the original overrides its defaults from the exemplar.
#[test]
fn shipped_scalars() {
    let Some(s) = shipped() else { return };
    let f = fire(&s);
    assert_eq!(f.max_strike_days.get(), 548);
    // Strike and no-road efficiency are raw f32 properties; only the funding percentages are scaled
    // by the f32 constant 0.01 (bits 0x3c23d70a), so 120% lands one ulp below 1.2 and 90% is exact.
    exact(f.strike_efficiency.get(), 0.2);
    exact(f.no_road_efficiency.get(), 0.8);
    exact(f.max_funding.get().0, f32::from_bits(0x3f99_9999));
    exact(f.strike_end_funding.get().0, 0.9);
}

/// Behaviour: with the shipped curve an unfunded station still gives 10% and half funding 25%. Why: the exemplar's efficiency curve is (0,10), (50,25), (75,45), (90,75), (100,100), (120,110).
#[test]
fn shipped_efficiency_curve() {
    let Some(s) = shipped() else { return };
    let f = fire(&s);
    let c = f.efficiency_curve.borrow();
    exact(c.get_output_value(0.0), 10.0);
    exact(c.get_output_value(50.0), 25.0);
    exact(c.get_output_value(95.0), 87.5);
    exact(c.get_output_value(150.0), 110.0);
}

/// Behaviour: with the shipped data strikes are certain with no funding and impossible from 70%. Why: the exemplar's strike curve is (0,100), (25,25), (50,10), (70,0).
#[test]
fn shipped_strike_curve() {
    let Some(s) = shipped() else { return };
    let f = fire(&s);
    let c = f.strike_curve.borrow();
    exact(c.get_output_value(0.0), 100.0);
    exact(c.get_output_value(25.0), 25.0);
    exact(c.get_output_value(80.0), 0.0);
}

/// Behaviour: a change of the fire tuning exemplar reloads the tunables, another exemplar does not. Why: the original compares the group and instance of the change message.
#[test]
fn tuning_change_reloads() {
    let s = Setup::new();
    let f = fire(&s);
    f.max_strike_days.set(99);
    let msg = |instance: u32| Msg::new().data(1, 0xe7e2_c2db).data(2, u64::from(instance)).message(0xc53d_10aa);
    assert!(f.do_message(&msg(0x28df_cf89)));
    assert_eq!(f.max_strike_days.get(), 99);
    assert!(f.do_message(&msg(0x68f5_524a)));
    assert_eq!(f.max_strike_days.get(), 60);
}

/// Behaviour: a station with no budget item does nothing. Why: the original leaves the funding at zero, where the default curve is zero.
#[test]
fn unbudgeted_station_has_no_efficiency() {
    let s = Setup::new();
    let f = fire(&s);
    exact(f.get_station_efficiency(&Station::at(0.0, 0.0).occ()), 0.0);
}

/// Behaviour: a station follows department funding unless funded locally. Why: the original picks the department percentage or the item's local funding.
#[test]
fn department_or_local_funding() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0);
    let d = s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.2, 0);
    exact(f.get_station_efficiency(&st.occ()), 0.5);
    let h = st.occ().as_property_holder();
    DepartmentBudgetInterface::add_locally_funded_object(&*d, h.as_ref(), K_BUDGET_PURPOSE);
    exact(f.get_station_efficiency(&st.occ()), 1.1);
}

/// Behaviour: a station on a lot without road access loses 20%; with road access or without a lot it does not. Why: the original multiplies only when a lot exists and lacks road access.
#[test]
fn road_access_matters() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0);
    full(&s, &st);
    exact(f.get_station_efficiency(&st.occ()), 1.0);
    *s.lots.lot.borrow_mut() = Some(Rc::new(Lot { road: true }));
    exact(f.get_station_efficiency(&st.occ()), 1.0);
    *s.lots.lot.borrow_mut() = Some(Rc::new(Lot { road: false }));
    exact(f.get_station_efficiency(&st.occ()), 0.8);
}

/// Behaviour: a striking station without road access suffers both penalties. Why: the original applies the road factor and then the strike factor.
#[test]
fn strike_and_no_road_multiply() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0).u32_prop(PROP_STRIKE_START_DAY, 2);
    full(&s, &st);
    exact(f.get_station_efficiency(&st.occ()), 0.5);
    *s.lots.lot.borrow_mut() = Some(Rc::new(Lot { road: false }));
    exact(f.get_station_efficiency(&st.occ()), 0.4);
}

/// Behaviour: the station effect needs both a value and a radius property, but a zero value is still an effect. Why: the original fails only when either lookup fails.
#[test]
fn station_effect_requires_both_properties() {
    let s = Setup::new();
    let f = fire(&s);
    let mut ef = ProtectionEffect::default();
    let mut unadjusted = 0;
    let no_radius = Station::at(0.0, 0.0).i32_prop(PROP_STATION_EFFECT[0], 50);
    assert!(!f.station_effect_ex(&no_radius.occ(), &mut ef, &mut unadjusted));
    let no_value = Station::at(0.0, 0.0).f32_prop(PROP_STATION_EFFECT[2], 50.0);
    assert!(!f.station_effect_ex(&no_value.occ(), &mut ef, &mut unadjusted));
    let zero = effect_station(0, 0, 50.0);
    assert!(f.station_effect_ex(&zero.occ(), &mut ef, &mut unadjusted));
}

/// Behaviour: the effect of a station sits at its position, scaled by efficiency, with the unscaled value kept aside. Why: the original copies the value before adjusting radius, value and edge.
#[test]
fn station_effect_is_scaled_and_placed() {
    let s = Setup::new();
    let f = fire(&s);
    let st = effect_station(100, 20, 200.0);
    s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 0);
    let mut ef = ProtectionEffect::default();
    let mut unadjusted = 0;
    assert!(f.station_effect_ex(&st.occ(), &mut ef, &mut unadjusted));
    assert_eq!((ef.value_c, ef.value_10, unadjusted), (50, 10, 100));
    exact(ef.radius, 100.0);
    assert_eq!((ef.x, ef.z), (40.0, 56.0));
}

/// Behaviour: a prop station is as efficient as the fire department, ignoring road access. Why: the original runs the department funding through the curve for prop occupants.
#[test]
fn prop_station_follows_department() {
    let s = Setup::new();
    let f = fire(&s);
    let d = s.budget.department(1, 0.5);
    *f.base.dept_budget.borrow_mut() = Some(d);
    *s.lots.lot.borrow_mut() = Some(Rc::new(Lot { road: false }));
    let st = effect_station(100, 20, 200.0);
    st.is_prop.set(true);
    let mut ef = ProtectionEffect::default();
    let mut unadjusted = 0;
    assert!(f.station_effect_ex(&st.occ(), &mut ef, &mut unadjusted));
    assert_eq!((ef.value_c, ef.value_10), (50, 10));
}

/// Behaviour: coverage of a non-station reads as zero. Why: the fire version zeroes both outputs before asking for the effect.
#[test]
fn coverage_of_non_station_is_zeroed() {
    let s = Setup::new();
    let f = fire(&s);
    let (mut c, mut r) = (3.0, 4.0);
    assert!(!f.get_occupant_coverage(&Station::at(0.0, 0.0).occ(), &Percentage(0.5), &mut c, &mut r));
    assert_eq!((c, r), (0.0, 0.0));
}

/// Behaviour: the reach of a wanted level is interpolated between center and edge values; above the center value it is nil and below the edge value it is the whole radius. Why: the original computes (value - wanted) * radius / (value - edge) with those two cuts.
#[test]
fn coverage_interpolates() {
    let s = Setup::new();
    let f = fire(&s);
    let st = effect_station(100, 20, 200.0);
    full(&s, &st);
    let (mut c, mut r) = (0.0, 0.0);
    assert!(f.get_occupant_coverage(&st.occ(), &Percentage(0.5), &mut c, &mut r));
    exact(r, 200.0);
    exact(c, 125.0);
    f.get_occupant_coverage(&st.occ(), &Percentage(0.1), &mut c, &mut r);
    exact(c, 200.0);
    f.get_occupant_coverage(&st.occ(), &Percentage(1.1), &mut c, &mut r);
    exact(c, 0.0);
}

/// Behaviour: the dispatch effect is the dispatch values scaled by efficiency; a zero value means none. Why: the original returns false on a zero value.
#[test]
fn dispatch_effect_and_radius() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(40.0, 56.0)
        .i32_prop(PROP_DISPATCH_EFFECT[0], 80)
        .i32_prop(PROP_DISPATCH_EFFECT[1], 20)
        .f32_prop(PROP_DISPATCH_EFFECT[2], 100.0);
    s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 0);
    let mut ef = ProtectionEffect::default();
    assert!(f.protection_get_dispatch_effect(Some(&st.occ()), &mut ef));
    assert_eq!((ef.value_c, ef.value_10, ef.x, ef.z), (40, 10, 0.0, 0.0));
    exact(f.get_station_dispatch_radius(Some(&st.occ())), 50.0);
    exact(f.get_station_dispatch_radius(Some(&Station::at(0.0, 0.0).occ())), 0.0);
}

/// Behaviour: a fire station is any occupant with the station radius property. Why: the original tests that property only.
#[test]
fn fire_station_needs_radius() {
    let s = Setup::new();
    let f = fire(&s);
    assert!(f.is_fire_station(&effect_station(1, 1, 1.0).occ()));
    assert!(!f.is_fire_station(&Station::at(0.0, 0.0).occ()));
}

/// Behaviour: station funding reads the item's local percentage and cost and sets them on its department. Why: the original fails without an item, or without a department when setting.
#[test]
fn station_funding_get_and_set() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0);
    let (mut cost, mut pct) = (-1, Percentage(-1.0));
    assert!(!f.get_station_funding(&st.occ(), Some(&mut cost), Some(&mut pct)));
    assert!(!f.set_station_funding(&st.occ(), &Percentage(0.3)));
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 0.75, 400);
    assert!(f.get_station_funding(&st.occ(), Some(&mut cost), Some(&mut pct)));
    assert_eq!((cost, pct.0), (400, 0.75));
    assert!(!f.set_station_funding(&st.occ(), &Percentage(0.3)));
    let d = s.budget.department(1, 1.0);
    assert!(f.set_station_funding(&st.occ(), &Percentage(0.3)));
    assert_eq!(d.percent_set.borrow()[0].2, K_BUDGET_PURPOSE);
}

/// Behaviour: the amount asked by the protection base is the item cost; asking without an output succeeds. Why: the original returns true on a null output.
#[test]
fn protection_funding_amount() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0);
    assert!(f.protection_get_station_funding(&st.occ(), None));
    let mut n = 0;
    assert!(!f.protection_get_station_funding(&st.occ(), Some(&mut n)));
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 275);
    assert!(f.protection_get_station_funding(&st.occ(), Some(&mut n)));
    assert_eq!(n, 275);
}

/// Behaviour: dispatches are limited to the station's engines and base numbers are stored per station. Why: the original masks the flags with the low `count` bits and fails on a missing property.
#[test]
fn dispatches_at_station() {
    let s = Setup::new();
    let f = fire(&s);
    let st = Station::at(0.0, 0.0).u32_prop(PROP_DISPATCH_COUNT, 2);
    let (mut m, mut b, mut n) = (0, 0, 0);
    assert!(!f.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), None, None));
    f.protection_set_station_availability_flags(&st.occ(), 0b1110);
    assert!(!f.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), Some(&mut b), Some(&mut n)));
    f.protection_set_station_base_call_number(&st.occ(), 21);
    assert!(f.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), Some(&mut b), Some(&mut n)));
    assert_eq!((m, b, n), (0b10, 21, 2));
}

/// Behaviour: the total dispatch count sums the stations, treating a missing property as zero. Why: the original adds zero for it.
#[test]
fn total_dispatch_count() {
    let s = Setup::new();
    let f = fire(&s);
    assert_eq!(f.get_total_dispatch_count(), 0);
    for st in [Station::at(0.0, 0.0).u32_prop(PROP_DISPATCH_COUNT, 4), Station::at(0.0, 0.0)] {
        f.base.stations.borrow_mut().push(Some(st.occ()));
    }
    assert_eq!(f.get_total_dispatch_count(), 4);
}

/// Behaviour: fire answers only fire dispatches and always sends the same vehicle. Why: the original accepts type 1 and writes fixed identifiers with an empty key.
#[test]
fn fire_dispatch_identity() {
    let s = Setup::new();
    let f = fire(&s);
    assert!(DispatchSource::can_handle_dispatch_type(&*f, 1));
    assert!(!DispatchSource::can_handle_dispatch_type(&*f, 0));
    let (mut kind, mut extra) = (0, 0);
    let mut key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let target = Vector3::default();
    assert!(DispatchSource::get_dispatch_automata_properties(&*f, None, &mut kind, &mut key, &mut extra, &target));
    assert_eq!((kind, extra, key.type_id, key.group_id, key.instance_id), (0x4202, 0x1_1882, 0, 0, 0));
}

/// Behaviour: the station list query replaces the caller's list. Why: the original copies its list over the destination.
#[test]
fn station_list_query() {
    let s = Setup::new();
    let f = fire(&s);
    f.base.stations.borrow_mut().push(Some(Station::at(0.0, 0.0).occ()));
    let mut out = vec![Station::at(1.0, 1.0).occ(), Station::at(2.0, 2.0).occ()];
    assert_eq!(f.get_fire_stations(&mut out), 1);
    assert_eq!(out.len(), 1);
    assert_eq!(FireProtectionSimulatorInterface::get_fire_station_count(&*f), 1);
}

/// Behaviour: each finished sweep records the covered percentage, the average coverage and the mean of police and fire coverage, then announces the cycle end. Why: the original writes (100 * police + 100 * fire) / 2 as the third value.
#[test]
fn end_of_cycle_records_history() {
    let s = Setup::new();
    let f = fire(&s);
    let police = PoliceSimulator::new();
    police.base.put_covered_fraction(0.8);
    ctx().set_police_sim(Some(police));
    f.base.put_covered_fraction(0.4);
    f.base.put_average_value(12.7);
    f.protection_end_of_cycle();
    assert_eq!(*s.history.records.borrow(), vec![(0x2a11_d203, 40), (0x2a11_d204, 12), (0xaaad_4d87, 60)]);
    assert_eq!(s.sent_ids(), vec![MSG_END_OF_CYCLE]);
}
