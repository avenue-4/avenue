//! Police strikes: starting, ending, chance, length and the striking-station queries.

use super::tests_support::*;
use super::*;

fn police(s: &Setup) -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    p.read_simulator_tunable_values();
    *p.base.city.borrow_mut() = Some(s.city.clone());
    *p.base.budget_sim.borrow_mut() = Some(s.budget.clone());
    *p.base.ms2.borrow_mut() = Some(s.world.ms2());
    *p.base.unadjusted_grid.borrow_mut() = Some(grid_i16());
    p.base.put_budget_purpose(K_BUDGET_PURPOSE);
    p
}

fn station(p: &PoliceSimulator) -> Rc<Station> {
    let st = Station::at(8.0, 8.0);
    p.base.stations.borrow_mut().push(Some(st.occ()));
    st
}

fn constant_curve(c: &mut ResponseCurve, y: f32) {
    c.set_response_curve_data(&[GridPoint { x: 0.0, y }, GridPoint { x: 100.0, y }]);
}

fn funded(s: &Setup, st: &Rc<Station>, local: f32) {
    s.budget.item(st, K_BUDGET_PURPOSE, 1, local, 0);
}

/// Behaviour: a station whose strike chance exceeds the draw goes on strike today and its pickets appear. Why: the original stores today's day number and adds the striking-police automata.
#[test]
fn certain_chance_starts_a_strike() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p);
    constant_curve(&mut p.st.borrow_mut().strike_curve, 200.0);
    assert!(p.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(1000));
    assert_eq!(*s.automata.calls.borrow(), vec![(true, "striking_police".to_string())]);
}

/// Behaviour: with no chance of striking nothing changes. Why: the original only stores a start day when the chance is above the draw.
#[test]
fn zero_chance_never_strikes() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p);
    constant_curve(&mut p.st.borrow_mut().strike_curve, 0.0);
    assert!(!p.update_striking_state(&st.occ()));
    assert!(!p.is_station_on_strike(&st.occ()));
    assert!(s.automata.calls.borrow().is_empty());
}

/// Behaviour: a strike ends once it has lasted longer than the maximum, even without funding. Why: the original compares the elapsed days unsigned against the maximum.
#[test]
fn long_strike_ends() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p).u32_prop(PROP_STRIKE_START_DAY, 989);
    funded(&s, &st, 0.0);
    assert!(p.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(0));
    assert_eq!(*s.automata.calls.borrow(), vec![(false, "striking_police".to_string())]);
}

/// Behaviour: on the last allowed day an underfunded strike goes on. Why: the original ends by duration only when the elapsed days are strictly more than the maximum.
#[test]
fn strike_continues_on_last_day_when_underfunded() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p).u32_prop(PROP_STRIKE_START_DAY, 990);
    funded(&s, &st, 0.5);
    assert!(!p.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(990));
}

/// Behaviour: restoring local funding to 90% ends a strike. Why: the original compares local funding greater than or equal to the end threshold.
#[test]
fn funding_at_threshold_ends_strike() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p).u32_prop(PROP_STRIKE_START_DAY, 999);
    funded(&s, &st, 0.9);
    assert!(p.update_striking_state(&st.occ()));
    assert!(!p.is_station_on_strike(&st.occ()));
}

/// Behaviour: a station with no budget item counts as fully funded and stops striking. Why: the original uses 1.0 when the item is missing.
#[test]
fn unbudgeted_strike_ends() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p).u32_prop(PROP_STRIKE_START_DAY, 999);
    assert!(p.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(0));
}

/// Behaviour: a station is on strike only with a non-zero start day. Why: the original tests the property and its value.
#[test]
fn strike_flag_needs_non_zero_day() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p);
    assert!(!p.is_station_on_strike(&st.occ()));
    let st = st.u32_prop(PROP_STRIKE_START_DAY, 0);
    assert!(!p.is_station_on_strike(&st.occ()));
    let st = st.u32_prop(PROP_STRIKE_START_DAY, 5);
    assert!(p.is_station_on_strike(&st.occ()));
}

/// Behaviour: beginning a strike records today, posts the event once, and a second call is refused. Why: the original returns false while a strike runs.
#[test]
fn begin_strike_once() {
    let s = Setup::new();
    let p = police(&s);
    let st = station(&p);
    assert!(p.begin_strike(Some(&st.occ())));
    assert!(!p.begin_strike(Some(&st.occ())));
    assert!(p.is_on_strike());
    assert_eq!(p.get_strike_start_date(), 1000);
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_STRIKE]);
}

/// Behaviour: the strike length counts days since it began and is -1 without a strike. Why: the original subtracts the start day from today, with -1 for a zero start.
#[test]
fn strike_length() {
    let s = Setup::new();
    let p = police(&s);
    assert_eq!(p.get_strike_length(), -1);
    p.begin_strike(None);
    s.clock.day.set(1012);
    assert_eq!(p.get_strike_length(), 12);
}

/// Behaviour: ending a strike clears the date and posts the end event; without a strike nothing happens. Why: the original guards on the strike flag.
#[test]
fn end_strike() {
    let s = Setup::new();
    let p = police(&s);
    assert!(!p.end_strike());
    p.begin_strike(None);
    assert!(p.end_strike());
    assert_eq!((p.is_on_strike(), p.get_strike_start_date()), (false, 0));
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_STRIKE, MSG_END_STRIKE]);
}

/// Behaviour: the monthly check starts a city strike when a station walks out. Why: the original begins the strike for striking stations once any state changed.
#[test]
fn monthly_check_starts_city_strike() {
    let s = Setup::new();
    let p = police(&s);
    station(&p);
    constant_curve(&mut p.st.borrow_mut().strike_curve, 200.0);
    p.check_for_strike_start_or_end();
    assert!(p.is_on_strike());
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_STRIKE]);
}

/// Behaviour: when the last striking station returns the city strike ends. Why: the original ends the strike when a change leaves no station striking.
#[test]
fn monthly_check_ends_city_strike() {
    let s = Setup::new();
    let p = police(&s);
    station(&p).u32_prop(PROP_STRIKE_START_DAY, 900);
    p.base.put_flag_e8(true);
    p.base.put_value_ec(900);
    p.check_for_strike_start_or_end();
    assert!(!p.is_on_strike());
    assert_eq!(s.sent_ids(), vec![MSG_END_STRIKE]);
}

/// Behaviour: a quiet city with no stations posts nothing. Why: the original returns when the station list is empty.
#[test]
fn monthly_check_without_stations() {
    let s = Setup::new();
    let p = police(&s);
    p.check_for_strike_start_or_end();
    assert!(!p.is_on_strike());
    assert!(s.sent_ids().is_empty());
}

/// Behaviour: while a strike runs the strike chance is 100%. Why: the original answers 1 when the flag is set.
#[test]
fn chance_during_strike_is_one() {
    let s = Setup::new();
    let p = police(&s);
    p.base.put_flag_e8(true);
    assert_eq!(p.get_chance_of_strike(), 1.0);
}

/// Behaviour: independent station chances combine as the chance that any strikes. Why: the original accumulates acc + p - p*acc; two stations at 60% give 84%.
#[test]
fn chances_accumulate_across_stations() {
    let s = Setup::new();
    let p = police(&s);
    assert_eq!(p.get_chance_of_strike(), 0.0);
    for _ in 0..2 {
        let st = station(&p);
        funded(&s, &st, 0.5);
    }
    assert!((p.get_chance_of_strike() - 0.84).abs() < 1e-5);
}

/// Behaviour: a station without a budget item is treated as fully funded for the chance. Why: the original evaluates the curve at 100, which is certain on the default curve.
#[test]
fn unbudgeted_chance_uses_full_funding() {
    let s = Setup::new();
    let p = police(&s);
    station(&p);
    assert!((p.get_chance_of_strike() - 1.0).abs() < 1e-5);
}

/// Behaviour: the striking list is empty when there is no city strike, whatever the stations say. Why: the original returns zero unless the simulator is on strike.
#[test]
fn striking_stations_need_a_city_strike() {
    let s = Setup::new();
    let p = police(&s);
    station(&p).u32_prop(PROP_STRIKE_START_DAY, 3);
    station(&p);
    let mut out = Vec::new();
    assert_eq!(p.get_striking_stations(&mut out), 0);
    p.base.put_flag_e8(true);
    assert_eq!(p.get_striking_stations(&mut out), 1);
    assert_eq!(out.len(), 1);
}

/// Behaviour: the monthly simulation rehabilitates prisoners and updates strikes. Why: the original runs rehabilitation, then the strike check.
#[test]
fn monthly_simulation_runs_rehabilitation_and_strikes() {
    let s = Setup::new();
    let p = police(&s);
    station(&p);
    constant_curve(&mut p.st.borrow_mut().strike_curve, 200.0);
    p.set_criminal_count(1000);
    p.do_monthly_simulation();
    assert_eq!(p.criminal_count(), 990);
    assert!(p.is_on_strike());
}
