//! Construction, plain getters and setters, strike flags, auto-budget switches, grid handles and
//! the average age of new residents.
use super::tests_common::*;
use super::*;

fn w(n: u32) -> BuildingOccupant_WealthType {
    BuildingOccupant_WealthType(n)
}

fn same<T: ?Sized>(a: Option<&Rc<T>>, b: &Rc<T>) -> bool {
    a.is_some_and(|a| Rc::ptr_eq(a, b))
}

/// Behaviour: a new simulator is empty: no population, not initialised, tracts of 4 cells for
/// population and quality, 1 for proximity, and "dirty" so the first daily pass recomputes
/// everything. Why: the original constructor sets these values and leaves everything else zero.
#[test]
fn a_new_simulator_starts_empty() {
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_population(), 0);
    assert!(!s.initialized());
    assert_eq!(s.proximity_tract_size(), 1);
    assert_eq!(s.population_tract_size(), 4);
    assert_eq!(s.quality_tract_size(), 4);
    assert_eq!(s.dirty_flag(), 1);
    assert_eq!(s.daily_state(), 0);
    assert_eq!(s.new_population(), 0);
    assert_eq!(s.age_sum(), 0);
    assert!(!s.population_tunables_read());
}

/// Behaviour: the tables of grids and occupant lists have a fixed size from the start: 7 school
/// coverage grids and lists, 3 hospital ones, all empty. Why: the original constructor resizes the
/// vectors to 7 and 3 entries and nulls every grid.
#[test]
fn a_new_simulator_has_the_fixed_size_tables() {
    let s = ResidentialSimulator::new();
    assert_eq!(s.grids_a8.borrow().len(), 7);
    assert_eq!(s.grids_c0.borrow().len(), 3);
    assert!(s.grids_a8.borrow().iter().all(Option::is_none));
    assert!(s.grids_c0.borrow().iter().all(Option::is_none));
    assert_eq!(s.occupant_lists_318.borrow().len(), 7);
    assert_eq!(s.occupant_lists_330.borrow().len(), 3);
    assert!(s.occupant_lists_318.borrow().iter().all(Vec::is_empty));
    assert!(s.occupant_lists_330.borrow().iter().all(Vec::is_empty));
}

/// Behaviour: a new simulator has no grids at all. Why: every grid pointer is null until Init
/// creates it.
#[test]
fn a_new_simulator_has_no_grids() {
    let s = ResidentialSimulator::new();
    assert!(s.get_school_average_grade_map().is_none());
    assert!(s.get_hospital_average_grade_map().is_none());
    assert!(s.get_average_age_map().is_none());
    for i in 0..3 {
        assert!(s.proximity_maps[i].borrow().is_none());
        assert!(s.population_grids[i].borrow().is_none());
        assert!(s.eq_grids[i].borrow().is_none());
        assert!(s.hq_grids[i].borrow().is_none());
    }
}

/// Behaviour: the scanning iterator of a new simulator is idle at the origin with a step of 1 and
/// an unbounded rectangle. Why: the original constructor sets the state to 0, position (0, 0),
/// step 1 and the rectangle to the full integer range; the origin is inside it, so no restart state.
#[test]
fn the_scanning_iterator_starts_idle_and_unbounded() {
    let s = ResidentialSimulator::new();
    let it = s.scan();
    assert_eq!((it.byte_0, it.value_4, it.value_8, it.value_c), (0, 0, 0, 1));
    assert_eq!(it.rect.left, i32::MIN);
    assert_eq!(it.rect.top, i32::MIN);
    assert_eq!(it.rect.right, i32::MAX);
    assert_eq!(it.rect.bottom, i32::MAX);
}

/// Behaviour: the class id of the simulator is the one saves are keyed by. Why: the original returns
/// the constant 1234223123.
#[test]
fn the_class_id_is_the_saved_one() {
    let s = ResidentialSimulator::new();
    assert_eq!(Serializable::get_gzclsid(&*s), 1_234_223_123);
    assert_eq!(CLSID_RESIDENTIAL_SIMULATOR, 1_234_223_123);
}

/// Behaviour: the population getter returns the city's resident counter. Why: the original returns
/// the stored counter as is.
#[test]
fn population_getter_returns_the_counter() {
    let s = ResidentialSimulator::new();
    s.set_population(123_456);
    assert_eq!(s.get_population(), 123_456);
}

/// Behaviour: the education and health upkeep totals are always 0 (the budget simulator pays
/// the buildings, not this one). Why: the original returns the constant 0 for both.
#[test]
fn upkeep_totals_are_always_zero() {
    let s = ResidentialSimulator::new();
    s.set_population(1000);
    assert_eq!(s.get_total_city_education_upkeep_cost(), 0);
    assert_eq!(s.get_total_city_health_upkeep_cost(), 0);
}

/// Behaviour: nobody is on strike in a new simulator, and the two departments strike
/// independently. Why: the original keeps one strike flag per department record.
#[test]
fn strike_flags_are_per_department() {
    let s = ResidentialSimulator::new();
    assert!(!s.school_is_on_strike());
    assert!(!s.health_is_on_strike());
    s.school.borrow_mut().on_strike = true;
    assert!(s.school_is_on_strike());
    assert!(!s.health_is_on_strike());
    s.health.borrow_mut().on_strike = true;
    s.school.borrow_mut().on_strike = false;
    assert!(s.health_is_on_strike());
    assert!(!s.school_is_on_strike());
}

/// Behaviour: ending a strike that is not happening does nothing and answers false, for each
/// department. Why: the original tests the strike flag first and returns 0 without posting a
/// message or touching the start day.
#[test]
fn ending_a_strike_that_is_not_on_does_nothing() {
    let s = ResidentialSimulator::new();
    s.school.borrow_mut().strike_start_day = 12;
    assert!(!s.end_school_strike());
    assert!(!s.end_health_strike());
    assert_eq!(s.school.borrow().strike_start_day, 12);
}

/// Behaviour: a department already on strike does not start another one: the call answers false and
/// keeps the original start day. Why: the original returns 0 when the flag is already set, before
/// reading the date.
#[test]
fn a_second_strike_does_not_restart_the_first() {
    let s = ResidentialSimulator::new();
    let mut d = DepartmentData::new();
    d.on_strike = true;
    d.strike_start_day = 40;
    assert!(!s.begin_strike(&mut d, None));
    assert!(d.on_strike);
    assert_eq!(d.strike_start_day, 40);
}

/// Behaviour: ending a strike through the record answers false when the department is not on
/// strike and changes nothing. Why: the original tests the flag before clearing it.
#[test]
fn end_strike_on_a_calm_department_is_false() {
    let s = ResidentialSimulator::new();
    let mut d = DepartmentData::new();
    d.strike_start_day = 5;
    assert!(!s.end_strike(&mut d, 3));
    assert_eq!(d.strike_start_day, 5);
}

/// Behaviour: the global auto-budget switches for schools and hospitals start off and are
/// independent of each other. Why: the original keeps them as two separate bytes, cleared by the
/// constructor.
#[test]
fn global_auto_budget_switches_are_independent() {
    let s = ResidentialSimulator::new();
    assert!(!s.get_global_auto_budget_for_schools());
    assert!(!s.get_global_auto_budget_for_hospitals());
    s.set_global_auto_budget_for_schools(true);
    assert!(s.get_global_auto_budget_for_schools());
    assert!(!s.get_global_auto_budget_for_hospitals());
    s.set_global_auto_budget_for_hospitals(true);
    s.set_global_auto_budget_for_schools(false);
    assert!(!s.get_global_auto_budget_for_schools());
    assert!(s.get_global_auto_budget_for_hospitals());
}

/// Behaviour: the proximity map is chosen by wealth level 1 to 3; any other value has no map.
/// Why: the original switches on the wealth type and returns null for the default case.
#[test]
fn proximity_map_is_chosen_by_wealth() {
    let s = ResidentialSimulator::new();
    let maps: Vec<_> = (0..3).map(|_| grid_u8(1)).collect();
    for (i, m) in maps.iter().enumerate() {
        *s.proximity_maps[i].borrow_mut() = Some(m.clone());
    }
    assert!(same(s.get_proximity_map(w(1)).as_ref(), &maps[0]));
    assert!(same(s.get_proximity_map(w(2)).as_ref(), &maps[1]));
    assert!(same(s.get_proximity_map(w(3)).as_ref(), &maps[2]));
    assert!(s.get_proximity_map(w(0)).is_none());
    assert!(s.get_proximity_map(w(4)).is_none());
}

/// Behaviour: the three EQ, HQ and population grids are handed out in wealth order. Why: the original
/// copies the three grid pointers in order (and adds a reference to each).
#[test]
fn quality_and_population_grids_are_handed_out_in_order() {
    let s = quality_sim(2, 1, [&[(0, 0, 1)], &[(0, 0, 2)], &[(0, 0, 3)]], [&[], &[], &[]], [&[], &[], &[]]);
    let (mut e0, mut e1, mut e2) = (None, None, None);
    s.get_eq_grids(&mut e0, &mut e1, &mut e2);
    for (got, i) in [(&e0, 0), (&e1, 1), (&e2, 2)] {
        assert!(same(got.as_ref(), s.eq_grids[i].borrow().as_ref().unwrap()));
    }
    let (mut h0, mut h1, mut h2) = (None, None, None);
    s.get_hq_grids(&mut h0, &mut h1, &mut h2);
    for (got, i) in [(&h0, 0), (&h1, 1), (&h2, 2)] {
        assert!(same(got.as_ref(), s.hq_grids[i].borrow().as_ref().unwrap()));
    }
    let (mut p0, mut p1, mut p2) = (None, None, None);
    s.get_population_grids(&mut p0, &mut p1, &mut p2);
    for (got, v) in [(&p0, 1u16), (&p1, 2), (&p2, 3)] {
        assert_eq!(got.as_ref().unwrap().get_tract_value(0, 0), v);
    }
}

/// Behaviour: the average-age, school-grade and hospital-grade maps are returned as stored. Why: the
/// original returns the member pointers.
#[test]
fn map_getters_return_the_stored_grids() {
    let s = ResidentialSimulator::new();
    let age = grid_u8(1);
    let school = grid_f32(1, &[]);
    let hospital = grid_f32(1, &[]);
    *s.average_age_map.borrow_mut() = Some(age.clone());
    *s.school_average_grade_map.borrow_mut() = Some(school.clone());
    *s.hospital_average_grade_map.borrow_mut() = Some(hospital.clone());
    assert!(same(s.get_average_age_map().as_ref(), &age));
    assert!(same(s.get_school_average_grade_map().as_ref(), &school));
    assert!(same(s.get_hospital_average_grade_map().as_ref(), &hospital));
}

/// Behaviour: with no buildings, the school and hospital counts are 0 and the lists come back empty.
/// Why: the original counts the entries of the per-group lists plus the extra list.
#[test]
fn no_buildings_means_no_school_or_hospital() {
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_school_building_count(), 0);
    assert_eq!(s.get_hospital_building_count(), 0);
    let mut out = Vec::new();
    s.get_school_buildings(&mut out, None);
    s.get_hospital_buildings(&mut out, None);
    assert!(out.is_empty());
}

/// Behaviour: without the tunables exemplar, new residents of wealth 1, 2 and 3 are aged 25, 30 and
/// 25. Why: the original keeps the byte table {25, 30, 25} when the lookup fails.
#[test]
fn average_new_age_defaults_without_the_exemplar() {
    let _rm = install_without_tuning();
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_average_new_age_by_wealth(w(1)), 25);
    assert_eq!(s.get_average_new_age_by_wealth(w(2)), 30);
    assert_eq!(s.get_average_new_age_by_wealth(w(3)), 25);
}

/// Behaviour: an exemplar without the age properties gives the same defaults. Why: the original only
/// overwrites the table entries whose property exists.
#[test]
fn average_new_age_defaults_with_an_empty_exemplar() {
    let _rm = install_tuning();
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_average_new_age_by_wealth(w(1)), 25);
    assert_eq!(s.get_average_new_age_by_wealth(w(2)), 30);
    assert_eq!(s.get_average_new_age_by_wealth(w(3)), 25);
}

/// Behaviour: each wealth level reads its own age property from the exemplar. Why: the original
/// reads three byte properties into the three table entries.
#[test]
fn average_new_age_comes_from_the_exemplar() {
    let rm = install_tuning();
    rm.set_u8(PROP_NEW_AGES[0], 20);
    rm.set_u8(PROP_NEW_AGES[1], 33);
    rm.set_u8(PROP_NEW_AGES[2], 41);
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_average_new_age_by_wealth(w(1)), 20);
    assert_eq!(s.get_average_new_age_by_wealth(w(2)), 33);
    assert_eq!(s.get_average_new_age_by_wealth(w(3)), 41);
}

/// Behaviour: setting one age property leaves the other two at their defaults. Why: a missing
/// property keeps the table entry.
#[test]
fn one_age_property_does_not_change_the_others() {
    let rm = install_tuning();
    rm.set_u8(PROP_NEW_AGES[1], 50);
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_average_new_age_by_wealth(w(1)), 25);
    assert_eq!(s.get_average_new_age_by_wealth(w(2)), 50);
    assert_eq!(s.get_average_new_age_by_wealth(w(3)), 25);
}

/// Behaviour: the toggle for tract tracking and the tract info output do nothing. Why: the
/// original bodies are empty.
#[test]
fn tract_tracking_hooks_do_nothing() {
    let s = ResidentialSimulator::new();
    s.toggle_tract_tracking(1, 2);
    s.track_tracts();
    s.output_tract_info(GridPoint { x: 1, y: 2 });
    assert_eq!(s.get_population(), 0);
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), a daily slice of
/// 4 ms gets a deadline 4 clock units after the clock read that starts it.
/// Why: `ResidentialSimulator::DoDailySimulation` builds its inline dynamic limit timers with a
/// deadline of `mach_absolute_time() + (float)ms * LimitTimer::sMillisecsToCyclesCoeff`, the
/// process-wide coefficient that starts at 1.0f and is only rewritten by the simulator's
/// calibration (B0606).
#[test]
fn daily_slice_budget_uses_the_limit_timer_coefficient() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let now = framework::clock::mach_absolute_time();
    let timer = start_limit_timer(4, &TIMER_HISTORY_POPULATION_CHANGE);
    assert_eq!(timer.deadline.wrapping_sub(now), 4);
}
