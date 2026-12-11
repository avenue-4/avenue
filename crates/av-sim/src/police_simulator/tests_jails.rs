//! Jails: capacity, prisoners, rehabilitation, monthly crime statistics and jailbreaks.

use super::tests_support::*;
use super::*;

fn police(s: &Setup) -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    p.read_simulator_tunable_values();
    *p.base.city.borrow_mut() = Some(s.city.clone());
    *p.base.budget_sim.borrow_mut() = Some(s.budget.clone());
    *p.base.ms2.borrow_mut() = Some(s.world.ms2());
    p.base.put_budget_purpose(K_BUDGET_PURPOSE);
    p
}

fn jail(p: &PoliceSimulator, capacity: u32) -> Rc<Station> {
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, capacity);
    p.jails.borrow_mut().push(Some(j.occ()));
    j
}

fn constant_curve(c: &mut ResponseCurve, y: f32) {
    c.set_response_curve_data(&[GridPoint { x: 0.0, y }, GridPoint { x: 100.0, y }]);
}

/// Behaviour: the prisoners of an under-filled system spread over the jails in proportion to their size. Why: the original computes one occupancy ratio from the summed capacity and applies it to each jail.
#[test]
fn prisoners_spread_by_occupancy() {
    let s = Setup::new();
    let p = police(&s);
    let (a, b) = (jail(&p, 100), jail(&p, 300));
    p.set_criminal_count(200);
    p.recalculate_criminal_statistics();
    assert_eq!((p.jail_capacity(), p.jail_population()), (400, 200));
    assert_eq!((a.read_u32(PROP_JAIL_POPULATION), b.read_u32(PROP_JAIL_POPULATION)), (Some(50), Some(150)));
}

/// Behaviour: with more criminals than places every jail is full, never over. Why: the original clamps the ratio to 1.
#[test]
fn overcrowded_jails_are_just_full() {
    let s = Setup::new();
    let p = police(&s);
    let a = jail(&p, 100);
    p.set_criminal_count(1000);
    p.recalculate_criminal_statistics();
    assert_eq!((p.jail_capacity(), p.jail_population()), (100, 100));
    assert_eq!(a.read_u32(PROP_JAIL_POPULATION), Some(100));
}

/// Behaviour: a city without jails reports no capacity and no prisoners. Why: the original zeroes both totals before walking the empty list.
#[test]
fn no_jails_no_totals() {
    let s = Setup::new();
    let p = police(&s);
    p.set_jail_capacity(5);
    p.set_jail_population(7);
    p.set_criminal_count(40);
    p.recalculate_criminal_statistics();
    assert_eq!((p.jail_capacity(), p.jail_population(), p.criminal_count()), (0, 0, 40));
}

/// Behaviour: a jail funded at half through its department offers half the places. Why: the original runs the department's funding times 100 through the jail curve and scales the capacity by it.
#[test]
fn jail_funding_scales_capacity() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    s.budget.department(2, 0.5);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 1.0, 0);
    assert_eq!(p.get_jail_capacity_for_occupant(Some(&j.occ())), 50);
}

/// Behaviour: a locally funded jail uses its own funding instead of the department's. Why: the original asks the department whether the object is locally funded and then takes the budget item's percentage.
#[test]
fn locally_funded_jail_uses_item_funding() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    let d = s.budget.department(2, 0.5);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 1.2, 0);
    let h = j.occ().as_property_holder();
    DepartmentBudgetInterface::add_locally_funded_object(&*d, h.as_ref(), K_JAIL_BUDGET_PURPOSE);
    assert_eq!(p.get_jail_capacity_for_occupant(Some(&j.occ())), 110);
}

/// Behaviour: a jail without a budget item or without a department runs at full efficiency. Why: the original evaluates the curve at 100 in both cases.
#[test]
fn unbudgeted_jail_is_fully_efficient() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 80);
    assert_eq!(p.get_jail_capacity_for_occupant(Some(&j.occ())), 80);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 77, 0.1, 0);
    assert_eq!(p.get_jail_capacity_for_occupant(Some(&j.occ())), 80);
}

/// Behaviour: the jailed share is prisoners over places, capped at 1. Why: the original answers 1 when criminals exceed the capacity and the quotient otherwise.
#[test]
fn jailed_percentage() {
    let s = Setup::new();
    let p = police(&s);
    p.set_jail_capacity(100);
    p.set_criminal_count(50);
    assert_eq!(p.get_jailed_percentage(), 0.5);
    p.set_criminal_count(101);
    assert_eq!(p.get_jailed_percentage(), 1.0);
}

/// Behaviour: only an occupant with a jail capacity counts as a jail. Why: the original tests for that property alone.
#[test]
fn jail_is_recognised_by_capacity_property() {
    let s = Setup::new();
    let p = police(&s);
    let j = Station::at(0.0, 0.0).u32_prop(PROP_JAIL_CAPACITY, 0);
    let n = Station::at(0.0, 0.0);
    assert!(p.is_jail(Some(&j.occ())));
    assert!(!p.is_jail(Some(&n.occ())));
}

/// Behaviour: each month the rehabilitation rate releases that share of the criminals and the jails are recounted. Why: the original rounds criminals times rate and subtracts it.
#[test]
fn monthly_rehabilitation_releases_share() {
    let s = Setup::new();
    let p = police(&s);
    jail(&p, 2000);
    p.set_criminal_count(1000);
    p.do_monthly_criminal_rehabilitation();
    assert_eq!((p.criminal_count(), p.jail_population()), (990, 990));
}

/// Behaviour: with too few criminals for the rate to round to one nobody is released and nothing is recounted. Why: the original returns early when the rounded release is zero.
#[test]
fn rehabilitation_of_a_handful_does_nothing() {
    let s = Setup::new();
    let p = police(&s);
    jail(&p, 2000);
    p.set_criminal_count(30);
    p.set_jail_population(12345);
    p.do_monthly_criminal_rehabilitation();
    assert_eq!((p.criminal_count(), p.jail_population()), (30, 12345));
}

/// Behaviour: the release never leaves a negative number of criminals. Why: the original clamps the result at zero.
#[test]
fn release_is_clamped_at_zero() {
    assert_eq!(criminals_after_release(3, 100, 0.5), Some(0));
    assert_eq!(criminals_after_release(100, 100, 0.25), Some(75));
    assert_eq!(criminals_after_release(100, 0, 0.25), None);
}

/// Behaviour: the month's arrests join the prisoners, the month totals move to "last month" and the history records last month's crimes and arrests. Why: the original shifts the counters in that order and records the two values.
#[test]
fn monthly_crime_stats_roll_over() {
    let s = Setup::new();
    let p = police(&s);
    jail(&p, 100);
    p.set_criminal_count(10);
    p.set_arrests(5);
    p.set_crimes(9);
    p.process_monthly_crime_stats();
    assert_eq!((p.criminal_count(), p.jail_population()), (15, 15));
    assert_eq!((p.arrests(), p.crimes()), (0, 0));
    assert_eq!((p.last_month_arrests(), p.last_month_crimes()), (5, 9));
    assert_eq!(*s.history.records.borrow(), vec![(0x0a5c_c155, 9), (0x0a5c_c156, 5)]);
}

/// Behaviour: each police station moves this month's crimes and arrests to last month. Why: the original turns the month in every station's statistics vector.
#[test]
fn monthly_stats_turn_each_station() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0).u32_list(PROP_STATION_CRIME_STATS, &[1, 2, 3, 4]);
    p.base.stations.borrow_mut().push(Some(st.occ()));
    p.process_monthly_crime_stats();
    assert_eq!(st.read_u32_list(PROP_STATION_CRIME_STATS), vec![3, 4, 0, 0]);
}

/// Behaviour: a station without statistics starts at zero; a crime counts one, an arrest counts a crime and an arrest. Why: the original creates four zeros and increments the third and fourth slots.
#[test]
fn station_crime_statistics_update() {
    let _s = Setup::new();
    let st = Station::at(0.0, 0.0);
    PoliceSimulator::update_police_station_crime_stats(&st.occ(), K_CRIME_UNSOLVED);
    assert_eq!(st.read_u32_list(PROP_STATION_CRIME_STATS), vec![0, 0, 1, 0]);
    PoliceSimulator::update_police_station_crime_stats(&st.occ(), K_CRIME_ARRESTED);
    assert_eq!(st.read_u32_list(PROP_STATION_CRIME_STATS), vec![0, 0, 2, 1]);
}

/// Behaviour: the station query reports last month's crimes and arrests, or zero without statistics. Why: the original reads the first and second slots of the vector.
#[test]
fn station_counts_are_last_month() {
    let s = Setup::new();
    let p = police(&s);
    let st = Station::at(0.0, 0.0).u32_list(PROP_STATION_CRIME_STATS, &[7, 3, 20, 10]);
    assert_eq!((p.get_police_station_crime_count(&st.occ()), p.get_police_station_arrest_count(&st.occ())), (7, 3));
    let bare = Station::at(0.0, 0.0);
    assert_eq!((p.get_police_station_crime_count(&bare.occ()), p.get_police_station_arrest_count(&bare.occ())), (0, 0));
}

/// Behaviour: at month's end the criminals above 110% of capacity are returned to the streets and added to the unsolved crimes, which reset. Why: the original truncates capacity times 1.1 and returns the excess plus the counter.
#[test]
fn unjailed_excess_is_returned_and_clamped() {
    let s = Setup::new();
    let p = police(&s);
    p.set_jail_capacity(100);
    p.set_criminal_count(150);
    p.set_unsolved_crimes(7);
    assert_eq!(p.reset_unjailed_criminals(), 47);
    assert_eq!((p.criminal_count(), p.unsolved_crimes()), (110, 0));
}

/// Behaviour: below the limit only the unsolved crimes are returned and the prisoners stay. Why: the original compares the criminals with the truncated limit.
#[test]
fn unjailed_below_limit_returns_unsolved() {
    let s = Setup::new();
    let p = police(&s);
    p.set_jail_capacity(100);
    p.set_criminal_count(90);
    p.set_unsolved_crimes(7);
    assert_eq!(p.reset_unjailed_criminals(), 7);
    assert_eq!((p.criminal_count(), p.unsolved_crimes()), (90, 0));
}

/// Behaviour: a jail's current upkeep is its local funding share of the item cost, truncated. Why: the original multiplies the two as floats and converts to an integer.
#[test]
fn jail_upkeep_cost() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 10);
    assert_eq!(p.get_jail_current_upkeep_cost(&*j.occ()), 0);
    s.budget.item(&j, K_JAIL_BUDGET_PURPOSE, 2, 0.5, 1001);
    assert_eq!(p.get_jail_current_upkeep_cost(&*j.occ()), 500);
}

/// Behaviour: a jail with no prisoners in the system cannot break out. Why: the original returns zero while the jailed total is not positive.
#[test]
fn no_jailbreak_without_prisoners() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    assert_eq!(p.get_chance_of_jailbreak(Some(&j.occ())), 0.0);
    assert_eq!(p.get_chance_of_jailbreak(None), 0.0);
}

/// Behaviour: the jailbreak chance follows occupancy through the curve. Why: the original evaluates occupancy times 100 and scales by 0.01; the default curve gives 60 at half full.
#[test]
fn jailbreak_chance_follows_occupancy() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    p.set_jail_capacity(100);
    p.set_jail_population(50);
    p.set_criminal_count(50);
    assert!((p.get_chance_of_jailbreak(Some(&j.occ())) - 0.6).abs() < 1e-5);
}

/// Behaviour: a jailbreak releases a drawn share of that jail's places, posts the event and shows the escapees. Why: the original rounds capacity times the drawn fraction, subtracts it, recounts and adds the jailbreak automata.
#[test]
fn begin_jailbreak_releases_prisoners() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    p.set_escape_min(0.5);
    p.set_escape_max(0.5);
    p.set_criminal_count(80);
    assert!(p.begin_jailbreak(Some(&j.occ())));
    assert_eq!((p.criminal_count(), p.jail_population()), (30, 30));
    assert!(p.is_in_jailbreak(Some(&j.occ())));
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_JAILBREAK]);
    assert_eq!(*s.automata.calls.borrow(), vec![(true, "jailbreak".to_string())]);
}

/// Behaviour: a jail already in a jailbreak, or a building that is no jail, cannot start one. Why: the original rejects both before drawing.
#[test]
fn jailbreak_cannot_repeat_or_hit_non_jail() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    assert!(p.begin_jailbreak(Some(&j.occ())));
    assert!(!p.begin_jailbreak(Some(&j.occ())));
    assert!(!p.begin_jailbreak(Some(&Station::at(0.0, 0.0).occ())));
    assert!(!p.begin_jailbreak(None));
    assert_eq!(p.jailbreaks.borrow().len(), 1);
}

/// Behaviour: ending a jailbreak removes the escape and posts the event; the call answers false. Why: the original returns zero on every path.
#[test]
fn end_jailbreak_removes_it() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    p.jailbreaks.borrow_mut().push(Some(j.occ()));
    assert!(!p.end_jailbreak(Some(&j.occ())));
    assert!(p.jailbreaks.borrow().is_empty());
    assert_eq!(s.sent_ids(), vec![MSG_END_JAILBREAK]);
    assert_eq!(*s.automata.calls.borrow(), vec![(false, "jailbreak".to_string())]);
}

/// Behaviour: ending a jail that is not escaping posts nothing but still clears its escape automata. Why: the original removes the automata before searching the list.
#[test]
fn end_jailbreak_of_a_quiet_jail() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    assert!(!p.end_jailbreak(Some(&j.occ())));
    assert!(s.sent_ids().is_empty());
    assert_eq!(s.automata.calls.borrow().len(), 1);
}

/// Behaviour: a jailbreak ends once occupancy falls strictly below the end threshold. Why: the original compares threshold greater than the jailed share.
#[test]
fn jailbreak_ends_below_threshold_only() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    p.jailbreaks.borrow_mut().push(Some(j.occ()));
    p.set_jail_capacity(100);
    p.set_criminal_count(50);
    p.check_for_jailbreak_end();
    assert_eq!(p.jailbreaks.borrow().len(), 1, "equal to the 50% default keeps it");
    p.set_criminal_count(49);
    p.check_for_jailbreak_end();
    assert!(p.jailbreaks.borrow().is_empty());
}

/// Behaviour: a certain chance starts a jailbreak in a full jail. Why: the original begins one whenever the chance exceeds a uniform draw.
#[test]
fn certain_chance_starts_jailbreak() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 100);
    constant_curve(&mut p.st.borrow_mut().jailbreak_curve, 200.0);
    p.set_jail_capacity(100);
    p.set_jail_population(100);
    p.set_criminal_count(100);
    p.check_for_jailbreak_start();
    assert!(p.is_in_jailbreak(Some(&j.occ())));
}

/// Behaviour: a zero chance starts nothing and does not consume a random draw. Why: the original only draws when the chance is above zero.
#[test]
fn zero_chance_draws_nothing() {
    let s = Setup::new();
    let p = police(&s);
    jail(&p, 100);
    constant_curve(&mut p.st.borrow_mut().jailbreak_curve, 0.0);
    p.set_jail_population(100);
    *p.base.rng.borrow_mut() = framework::random::Random::new(1234);
    p.check_for_jailbreak_start();
    let got = p.base.rng.borrow_mut().random_double_uniform();
    assert_eq!(got, framework::random::Random::new(1234).random_double_uniform());
    assert!(p.jailbreaks.borrow().is_empty());
}

/// Behaviour: with no jailbreak the list query leaves the caller's list alone, otherwise it replaces it. Why: the original returns zero for an empty escape list and copies the list otherwise.
#[test]
fn jailbreak_buildings_query() {
    let s = Setup::new();
    let p = police(&s);
    let j = jail(&p, 10);
    let mut out = vec![Station::at(1.0, 1.0).occ()];
    assert_eq!(p.get_jailbreak_buildings(&mut out), 0);
    assert_eq!(out.len(), 1);
    p.jailbreaks.borrow_mut().push(Some(j.occ()));
    assert_eq!(p.get_jailbreak_buildings(&mut out), 1);
    assert_eq!(out.len(), 1);
    assert!(same_occ(Some(&out[0]), &j.occ()));
}
