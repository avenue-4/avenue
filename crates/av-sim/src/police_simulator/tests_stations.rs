//! Police stations: efficiency, coverage, funding, dispatches and station events.

use super::tests_support::*;
use super::*;
use av_testkit::Msg;
use av_testkit::api::FakeLotInterface;

fn police(s: &Setup) -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    p.read_simulator_tunable_values();
    *p.base.city.borrow_mut() = Some(s.city.clone());
    *p.base.budget_sim.borrow_mut() = Some(s.budget.clone());
    *p.base.ms2.borrow_mut() = Some(s.world.ms2());
    p.base.put_budget_purpose(K_BUDGET_PURPOSE);
    p
}

fn effect_station(value: i32, edge: i32, radius: f32) -> Rc<Station> {
    Station::at(40.0, 56.0)
        .i32_prop(PROP_STATION_EFFECT[0], value)
        .i32_prop(PROP_STATION_EFFECT[1], edge)
        .f32_prop(PROP_STATION_EFFECT[2], radius)
}

/// Asserts bit-exact f32 equality: the expected literals are the exact f32 values the formulas produce.
fn exact(a: f32, b: f32) {
    assert_eq!(a.to_bits(), b.to_bits(), "{a} != {b}");
}

/// Behaviour: a station with no budget item does nothing. Why: the original leaves the funding at zero, where the curve is zero.
#[test]
fn unbudgeted_station_has_no_efficiency() {
    let s = Setup::new();
    let p = police(&s);
    exact(p.get_station_efficiency(&Station::at(0.0, 0.0).occ()), 0.0);
}

/// Behaviour: a budgeted station without a department works at full efficiency. Why: the original uses funding 1.0.
#[test]
fn station_without_department_is_full() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0);
    s.budget.item(&st, K_BUDGET_PURPOSE, 9, 0.1, 0);
    exact(p.get_station_efficiency(&st.occ()), 1.0);
}

/// Behaviour: a station follows its department's funding unless funded locally. Why: the original picks the department percentage or the item's local funding.
#[test]
fn department_or_local_funding_sets_efficiency() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0);
    let d = s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.2, 0);
    exact(p.get_station_efficiency(&st.occ()), 0.5);
    let h = st.occ().as_property_holder();
    DepartmentBudgetInterface::add_locally_funded_object(&*d, h.as_ref(), K_BUDGET_PURPOSE);
    exact(p.get_station_efficiency(&st.occ()), 1.1);
}

/// Behaviour: a striking station works at the strike fraction of its efficiency. Why: the original multiplies by the strike efficiency, half by default.
#[test]
fn striking_station_is_halved() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0).u32_prop(PROP_STRIKE_START_DAY, 7);
    s.budget.item(&st, K_BUDGET_PURPOSE, 9, 1.0, 0);
    exact(p.get_station_efficiency(&st.occ()), 0.5);
}

/// Behaviour: a station without a protection value covers nothing and leaves the answers as they were. Why: the original returns before writing the outputs.
#[test]
fn coverage_without_effect_keeps_outputs() {
    let s = Setup::new();
    let p = police(&s);
    let (mut c, mut r) = (3.0, 4.0);
    assert!(!p.get_occupant_coverage(&Station::at(0.0, 0.0).occ(), &Percentage(0.5), &mut c, &mut r));
    assert_eq!((c, r), (3.0, 4.0));
}

/// Behaviour: the reach of a wanted protection level grows with the margin over the edge value. Why: the original interpolates (value - wanted) * radius / (value - edge).
#[test]
fn coverage_interpolates_between_center_and_edge() {
    let s = Setup::new();
    let p = police(&s);
    let st = effect_station(100, 20, 200.0);
    s.budget.item(&st, K_BUDGET_PURPOSE, 9, 1.0, 0);
    let (mut c, mut r) = (0.0, 0.0);
    assert!(p.get_occupant_coverage(&st.occ(), &Percentage(0.5), &mut c, &mut r));
    exact(r, 200.0);
    exact(c, 125.0);
    p.get_occupant_coverage(&st.occ(), &Percentage(0.1), &mut c, &mut r);
    exact(c, 200.0);
    p.get_occupant_coverage(&st.occ(), &Percentage(1.1), &mut c, &mut r);
    exact(c, 0.0);
}

/// Behaviour: a weakened station reaches less far and loses the level it can no longer give. Why: the original scales value, edge and radius by efficiency but measures the wanted level against the unscaled value.
#[test]
fn coverage_of_half_funded_station() {
    let s = Setup::new();
    let p = police(&s);
    let st = effect_station(100, 20, 200.0);
    s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 0);
    let (mut c, mut r) = (0.0, 0.0);
    assert!(p.get_occupant_coverage(&st.occ(), &Percentage(0.3), &mut c, &mut r));
    exact(r, 100.0);
    exact(c, 50.0);
}

/// Behaviour: a prop station is as efficient as the police department, ignoring its own budget item. Why: the original takes the department funding through the curve for prop occupants.
#[test]
fn prop_station_follows_department_funding() {
    let s = Setup::new();
    let p = police(&s);
    let d = s.budget.department(1, 0.5);
    *p.base.dept_budget.borrow_mut() = Some(d);
    let st = effect_station(100, 20, 200.0);
    st.is_prop.set(true);
    let mut ef = ProtectionEffect::default();
    let mut unadjusted = 0;
    assert!(p.station_effect_ex(&st.occ(), &mut ef, &mut unadjusted));
    assert_eq!((ef.value_c, ef.value_10, unadjusted), (50, 10, 100));
    exact(ef.radius, 100.0);
    assert_eq!((ef.x, ef.z), (40.0, 56.0));
}

/// Behaviour: the dispatch effect is the station's dispatch values scaled by efficiency; a zero value means no dispatch. Why: the original returns false on zero and adjusts otherwise.
#[test]
fn dispatch_effect_and_radius() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(40.0, 56.0)
        .i32_prop(PROP_DISPATCH_EFFECT[0], 80)
        .i32_prop(PROP_DISPATCH_EFFECT[1], 20)
        .f32_prop(PROP_DISPATCH_EFFECT[2], 100.0);
    s.budget.department(1, 0.5);
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 0);
    let mut ef = ProtectionEffect::default();
    assert!(p.protection_get_dispatch_effect(Some(&st.occ()), &mut ef));
    assert_eq!((ef.value_c, ef.value_10, ef.x, ef.z), (40, 10, 0.0, 0.0));
    exact(p.get_station_dispatch_radius(Some(&st.occ())), 50.0);
    exact(p.get_station_dispatch_radius(Some(&Station::at(0.0, 0.0).occ())), 0.0);
}

/// Behaviour: a police station is any occupant with the station radius property. Why: the original tests that property only.
#[test]
fn police_station_needs_radius() {
    let s = Setup::new();
    let p = police(&s);
    assert!(p.is_police_station(&effect_station(1, 1, 1.0).occ()));
    assert!(!p.is_police_station(&Station::at(0.0, 0.0).i32_prop(PROP_STATION_EFFECT[0], 4).occ()));
}

/// Behaviour: the station funding query reports the item's local percentage and cost, and fails without an item. Why: the original returns false when the budget has no item.
#[test]
fn station_funding_query() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0);
    let (mut cost, mut pct) = (-1, Percentage(-1.0));
    assert!(!p.get_station_funding(&st.occ(), Some(&mut cost), Some(&mut pct)));
    assert_eq!((cost, pct.0), (-1, -1.0));
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 0.75, 400);
    assert!(p.get_station_funding(&st.occ(), Some(&mut cost), Some(&mut pct)));
    assert_eq!((cost, pct.0), (400, 0.75));
}

/// Behaviour: setting station funding goes to the item's department and fails without one. Why: the original calls the department with the new percentage under the police purpose.
#[test]
fn set_station_funding() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0);
    assert!(!p.set_station_funding(&st.occ(), &Percentage(0.3)));
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 0.5, 0);
    assert!(!p.set_station_funding(&st.occ(), &Percentage(0.3)));
    let d = s.budget.department(1, 1.0);
    assert!(p.set_station_funding(&st.occ(), &Percentage(0.3)));
    let set = d.percent_set.borrow();
    assert_eq!(set.len(), 1);
    assert_eq!((set[0].1, set[0].2), (0.3, K_BUDGET_PURPOSE));
}

/// Behaviour: the funding amount asked by the protection base is the item cost; asking without an output always succeeds. Why: the original returns true on a null output before looking.
#[test]
fn protection_funding_amount() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0);
    assert!(p.protection_get_station_funding(&st.occ(), None));
    let mut n = 0;
    assert!(!p.protection_get_station_funding(&st.occ(), Some(&mut n)));
    s.budget.item(&st, K_BUDGET_PURPOSE, 1, 1.0, 275);
    assert!(p.protection_get_station_funding(&st.occ(), Some(&mut n)));
    assert_eq!(n, 275);
}

/// Behaviour: the total dispatch count adds every station, those without the property counting zero. Why: the original adds zero for a missing property.
#[test]
fn total_dispatch_count() {
    let s = Setup::new();
    let p = police(&s);
    assert_eq!(p.get_total_dispatch_count(), 0);
    for st in [Station::at(0.0, 0.0).u32_prop(PROP_DISPATCH_COUNT, 2), Station::at(0.0, 0.0)] {
        p.base.stations.borrow_mut().push(Some(st.occ()));
    }
    p.base.stations.borrow_mut().push(Some(Station::at(0.0, 0.0).u32_prop(PROP_DISPATCH_COUNT, 3).occ()));
    assert_eq!(p.get_total_dispatch_count(), 5);
}

/// Behaviour: available dispatches are limited to the station's count and a missing property fails the query. Why: the original masks the flags with the low `count` bits.
#[test]
fn dispatches_at_station() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0).u32_prop(PROP_DISPATCH_COUNT, 3);
    let (mut m, mut b, mut n) = (0, 0, 0);
    assert!(!p.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), None, Some(&mut n)));
    let st = st.u32_prop(PROP_DISPATCH_MASK, 0b11111);
    assert!(p.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), None, Some(&mut n)));
    assert_eq!((m, n), (0b111, 3));
    assert!(!p.get_dispatches_at_station(Some(&st.occ()), None, Some(&mut b), None));
    p.protection_set_station_base_call_number(&st.occ(), 11);
    p.protection_set_station_availability_flags(&st.occ(), 0b101);
    assert!(p.get_dispatches_at_station(Some(&st.occ()), Some(&mut m), Some(&mut b), None));
    assert_eq!((m, b), (0b101, 11));
}

/// Behaviour: police answer only police dispatches. Why: the original accepts dispatch type 0.
#[test]
fn handles_only_police_dispatch() {
    let s = Setup::new();
    let p = police(&s);
    assert!(p.can_handle_dispatch_type(0));
    assert!(!p.can_handle_dispatch_type(1));
}

/// Behaviour: the dispatched vehicle differs during a disaster. Why: the original picks one automaton while a disaster runs and another otherwise.
#[test]
fn dispatch_vehicle_depends_on_disaster() {
    let s = Setup::new();
    let p = police(&s);
    let (mut kind, mut extra) = (0, 0);
    let mut key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    assert!(p.get_dispatch_automata_properties(&mut kind, &mut key, &mut extra));
    assert_eq!((kind, extra), (0x4228, 0x1_1882));
    assert_eq!((key.type_id, key.group_id, key.instance_id), (0, 0, 0));
    s.disasters.ongoing.set(true);
    p.get_dispatch_automata_properties(&mut kind, &mut key, &mut extra);
    assert_eq!(kind, 0x4207);
}

/// Behaviour: the nearest station is the first of the closest ones by ground distance. Why: the original replaces the best only on a strictly smaller distance.
#[test]
fn nearest_station() {
    let s = Setup::new();
    let p = police(&s);
    assert!(p.get_nearest_station(0, 0).is_none());
    let far = Station::at(0.0, 0.0);
    let close = Station::at(56.0, 40.0);
    let tie = Station::at(56.0, 40.0);
    for st in [&far, &close, &tie] {
        p.base.stations.borrow_mut().push(Some(st.occ()));
    }
    let got = p.get_nearest_station(3, 2).expect("a station");
    assert!(same_occ(Some(&got), &close.occ()));
}

struct CrimeLot(i32, i32);
impl Object for CrimeLot {
    framework::interfaces! { CrimeLot { dyn LotInterface, dyn Object } }
}
impl FakeLotInterface for CrimeLot {
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (self.0, self.1);
    }
}

fn crime_at(p: &PoliceSimulator, x: i32, z: i32) {
    let lot = Rc::new(CrimeLot(x, z));
    framework::concrete_slot::publish_role(&(lot.clone() as Rc<dyn LotInterface>));
    let unknown: Rc<dyn Object> = lot;
    assert!(p.do_message(&Msg::new().unknown(unknown).message(MSG_CRIME)));
}

fn coverage_grid(p: &PoliceSimulator, x: i32, z: i32, v: u8) {
    let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
    g.set_tract_size_on(1, &Cells);
    g.set_tract_value(x, z, v);
    *p.base.adjusted_grid.borrow_mut() = Some(g);
}

/// Behaviour: a crime where police coverage is above the threshold ends in an arrest for the nearest station. Why: the original counts the arrest and the station's crime and arrest.
#[test]
fn covered_crime_ends_in_arrest() {
    let s = Setup::new();
    let p = police(&s);
    coverage_grid(&p, 1, 2, 17);
    let st = Station::at(24.0, 40.0);
    p.base.stations.borrow_mut().push(Some(st.occ()));
    crime_at(&p, 1, 2);
    assert_eq!((p.crimes(), p.arrests(), p.unsolved_crimes()), (1, 1, 0));
    assert_eq!(st.read_u32_list(PROP_STATION_CRIME_STATS), vec![0, 0, 1, 1]);
}

/// Behaviour: coverage equal to the threshold leaves the crime unsolved. Why: the original arrests only when the coverage is strictly greater.
#[test]
fn crime_at_threshold_is_unsolved() {
    let s = Setup::new();
    let p = police(&s);
    coverage_grid(&p, 3, 3, 16);
    let st = Station::at(0.0, 0.0);
    p.base.stations.borrow_mut().push(Some(st.occ()));
    crime_at(&p, 3, 3);
    assert_eq!((p.crimes(), p.arrests(), p.unsolved_crimes()), (1, 0, 1));
    assert_eq!(st.read_u32_list(PROP_STATION_CRIME_STATS), vec![0, 0, 1, 0]);
}

/// Behaviour: a crime in a city without police is still counted. Why: the original skips the station update when there is no station.
#[test]
fn crime_without_police() {
    let s = Setup::new();
    let p = police(&s);
    coverage_grid(&p, 0, 0, 0);
    crime_at(&p, 0, 0);
    assert_eq!((p.crimes(), p.unsolved_crimes()), (1, 1));
}

fn funding_message(d: &Rc<Dept>, id: u32) -> MessageRef {
    Msg::new().unknown(d.clone()).data(2, u64::from(id)).message(MSG_DEPARTMENT_FUNDING)
}

/// Behaviour: a change in jail department funding recounts the jails at once; other departments do not. Why: the original compares the message's department with the jail department.
#[test]
fn jail_funding_change_recounts() {
    let s = Setup::new();
    let p = police(&s);
    let police_dept = s.budget.department(1, 1.0);
    let jail_dept = s.budget.department(2, 0.5);
    *p.base.dept_budget.borrow_mut() = Some(police_dept);
    framework::concrete_slot::publish_role(&(jail_dept.clone() as Rc<dyn DepartmentBudgetInterface>));
    *p.jail_budget.borrow_mut() = Some(jail_dept.clone());
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, 100);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 1.0, 0);
    p.jails.borrow_mut().push(Some(j.occ()));
    p.do_message(&funding_message(&jail_dept, 3));
    assert_eq!(p.jail_capacity(), 0);
    p.do_message(&funding_message(&jail_dept, 2));
    assert_eq!(p.jail_capacity(), 50);
}

/// Behaviour: building a jail adds it to the jail list, funds it locally and counts its places. Why: the original appends it, adds it to the department's local objects under the jail purpose and recounts.
#[test]
fn inserted_jail_joins_the_system() {
    let s = Setup::new();
    let p = police(&s);
    let d = s.budget.department(2, 1.0);
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, 60);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 1.0, 0);
    p.do_occupant_inserted(&j.occ());
    assert_eq!((p.get_jail_count(), p.list_168.borrow().len(), p.jail_capacity()), (1, 1, 60));
    assert_eq!(d.local.borrow().len(), 1);
    assert_eq!(d.local.borrow()[0].1, K_JAIL_BUDGET_PURPOSE);
    assert!(s.sent_ids().is_empty(), "a jail is not a police station");
}

/// Behaviour: a jail with no budget item still counts but is not funded locally. Why: the original appends the jail before looking for its item.
#[test]
fn inserted_unbudgeted_jail() {
    let s = Setup::new();
    let p = police(&s);
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, 60);
    p.do_occupant_inserted(&j.occ());
    assert_eq!((p.get_jail_count(), p.list_168.borrow().len(), p.jail_capacity()), (1, 0, 60));
}

/// Behaviour: demolishing a jail removes its places and its local funding. Why: the original drops it from both lists, removes the local object and recounts.
#[test]
fn removed_jail_leaves_the_system() {
    let s = Setup::new();
    let p = police(&s);
    let d = s.budget.department(2, 1.0);
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, 60);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 1.0, 0);
    p.do_occupant_inserted(&j.occ());
    p.do_occupant_removed(&j.occ());
    assert_eq!((p.get_jail_count(), p.list_168.borrow().len(), p.jail_capacity()), (0, 0, 0));
    assert_eq!(d.removed.borrow().len(), 1);
}

/// Behaviour: a police station change or removal tells the interface to refresh. Why: the original posts the stations-changed message for stations only.
#[test]
fn station_events_post_refresh() {
    let s = Setup::new();
    let p = police(&s);
    let st = effect_station(1, 1, 1.0);
    p.do_occupant_changed(&st.occ());
    p.do_occupant_removed(&st.occ());
    p.do_occupant_changed(&Station::at(0.0, 0.0).occ());
    assert_eq!(s.sent_ids(), vec![MSG_POLICE_STATIONS_CHANGED, MSG_POLICE_STATIONS_CHANGED]);
}

/// Behaviour: non-building occupants never join the jails. Why: the original returns for any other occupant type.
#[test]
fn other_occupant_types_are_ignored() {
    let s = Setup::new();
    let p = police(&s);
    let j = Rc::new(Station {
        ty: 1,
        position: Cell::new([0.0; 3]),
        holder: ::av_lib::property::PropertyHolder::new().into_rc(),
        is_prop: Cell::new(false),
    })
    .u32_prop(PROP_JAIL_CAPACITY, 60);
    p.do_occupant_inserted(&j.occ());
    assert_eq!(p.get_jail_count(), 0);
}

/// Behaviour: the station and jail list queries replace the caller's list with a copy. Why: the original copies its list over the destination.
#[test]
fn list_queries_replace_output() {
    let s = Setup::new();
    let p = police(&s);
    p.base.stations.borrow_mut().push(Some(Station::at(0.0, 0.0).occ()));
    let mut out = vec![Station::at(1.0, 1.0).occ(), Station::at(2.0, 2.0).occ()];
    assert_eq!(p.get_police_stations(&mut out), 1);
    assert_eq!((out.len(), p.get_police_station_count()), (1, 1));
    assert_eq!(p.get_jails(&mut out), 0);
    assert!(out.is_empty());
}

/// Behaviour: each finished sweep records the covered share as a percentage and the average coverage, and announces the cycle end. Why: the original truncates both to integers into history.
#[test]
fn end_of_cycle_records_history() {
    let s = Setup::new();
    let p = police(&s);
    p.base.put_covered_fraction(0.5);
    p.base.put_average_value(37.9);
    p.protection_end_of_cycle();
    assert_eq!(*s.history.records.borrow(), vec![(0x4a11_d354, 50), (0x4a11_d355, 37)]);
    assert_eq!(s.sent_ids(), vec![MSG_END_OF_CYCLE]);
}
