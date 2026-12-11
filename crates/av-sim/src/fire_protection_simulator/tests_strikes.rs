//! Fire strikes and the fire protection save record.

use super::*;
use crate::police_simulator::tests_support::*;
use av_testkit::RamSegment;

fn fire(s: &Setup) -> Rc<FireProtectionSimulator> {
    let f = FireProtectionSimulator::new();
    f.read_simulator_tunable_values();
    *f.base.city.borrow_mut() = Some(s.city.clone());
    *f.base.budget_sim.borrow_mut() = Some(s.budget.clone());
    *f.base.ms2.borrow_mut() = Some(s.world.ms2());
    *f.base.unadjusted_grid.borrow_mut() = Some(grid_i16());
    f.base.put_budget_purpose(K_BUDGET_PURPOSE);
    f
}

fn station(f: &FireProtectionSimulator) -> Rc<Station> {
    let st = Station::at(8.0, 8.0);
    f.base.stations.borrow_mut().push(Some(st.occ()));
    st
}

fn constant_curve(c: &RefCell<ResponseCurve>, y: f32) {
    c.borrow_mut().set_response_curve_data(&[GridPoint { x: 0.0, y }, GridPoint { x: 100.0, y }]);
}

fn funded(s: &Setup, st: &Rc<Station>, local: f32) {
    s.budget.item(st, K_BUDGET_PURPOSE, 1, local, 0);
}

/// Behaviour: a chance above the whole draw range starts a strike today with its pickets. Why: the original draws between 0 and 100 and stores today when the curve is higher.
#[test]
fn certain_chance_starts_strike() {
    let s = Setup::new();
    let f = fire(&s);
    let st = station(&f);
    constant_curve(&f.strike_curve, 200.0);
    assert!(f.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(1000));
    assert_eq!(*s.automata.calls.borrow(), vec![(true, "striking_fire".to_string())]);
}

/// Behaviour: with no chance nothing changes. Why: the original only strikes when the curve is above the draw.
#[test]
fn zero_chance_never_strikes() {
    let s = Setup::new();
    let f = fire(&s);
    let st = station(&f);
    constant_curve(&f.strike_curve, 0.0);
    assert!(!f.update_striking_state(&st.occ()));
    assert!(!f.is_station_on_strike(&st.occ()));
}

/// Behaviour: a strike longer than 60 days ends even without funding. Why: the original compares elapsed days strictly above the maximum.
#[test]
fn long_strike_ends() {
    let s = Setup::new();
    let f = fire(&s);
    let st = station(&f).u32_prop(PROP_STRIKE_START_DAY, 939);
    funded(&s, &st, 0.0);
    assert!(f.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(0));
    assert_eq!(*s.automata.calls.borrow(), vec![(false, "striking_fire".to_string())]);
}

/// Behaviour: on the sixtieth day an underfunded strike goes on. Why: the original ends only past the maximum.
#[test]
fn strike_continues_on_last_day() {
    let s = Setup::new();
    let f = fire(&s);
    let st = station(&f).u32_prop(PROP_STRIKE_START_DAY, 940);
    funded(&s, &st, 0.89);
    assert!(!f.update_striking_state(&st.occ()));
    assert_eq!(st.read_u32(PROP_STRIKE_START_DAY), Some(940));
}

/// Behaviour: 90% local funding ends a strike, and so does a missing budget item. Why: the original ends at funding >= threshold and treats no item as 1.0.
#[test]
fn funding_ends_strike() {
    let s = Setup::new();
    let f = fire(&s);
    let a = station(&f).u32_prop(PROP_STRIKE_START_DAY, 999);
    funded(&s, &a, 0.9);
    let b = station(&f).u32_prop(PROP_STRIKE_START_DAY, 999);
    assert!(f.update_striking_state(&a.occ()));
    assert!(f.update_striking_state(&b.occ()));
    assert!(!f.is_station_on_strike(&a.occ()) && !f.is_station_on_strike(&b.occ()));
}

/// Behaviour: beginning a strike records today and posts once; ending clears it. Why: the original guards both with the strike flag.
#[test]
fn begin_and_end_strike() {
    let s = Setup::new();
    let f = fire(&s);
    assert!(!f.end_strike());
    assert_eq!(f.get_strike_length(), -1);
    assert!(f.begin_strike(None));
    assert!(!f.begin_strike(None));
    s.clock.day.set(1007);
    assert_eq!(f.get_strike_length(), 7);
    assert!(f.end_strike());
    assert_eq!(f.get_strike_length(), -1);
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_STRIKE, MSG_END_STRIKE]);
}

/// Behaviour: the fire striking list counts stations on strike even without a city strike. Why: unlike police, the original walks the list without testing the flag.
#[test]
fn striking_stations_ignore_city_flag() {
    let s = Setup::new();
    let f = fire(&s);
    station(&f).u32_prop(PROP_STRIKE_START_DAY, 3);
    station(&f);
    let mut out = Vec::new();
    assert_eq!(f.get_striking_stations(&mut out), 1);
    assert_eq!(out.len(), 1);
}

/// Behaviour: independent station chances combine into the chance that any strikes. Why: the original accumulates acc + p - p*acc with p the curve times 0.01.
#[test]
fn chances_accumulate() {
    let s = Setup::new();
    let f = fire(&s);
    assert_eq!(f.get_chance_of_strike(), 0.0);
    for _ in 0..2 {
        let st = station(&f);
        funded(&s, &st, 0.5);
    }
    assert!((f.get_chance_of_strike() - 0.84).abs() < 1e-5);
    f.base.put_flag_e8(true);
    assert_eq!(f.get_chance_of_strike(), 1.0);
}

/// Behaviour: the monthly update starts a city strike when a station walks out. Why: the original begins the strike on striking stations after a change.
#[test]
fn monthly_starts_city_strike() {
    let s = Setup::new();
    let f = fire(&s);
    station(&f);
    station(&f);
    constant_curve(&f.strike_curve, 200.0);
    f.do_monthly_simulation();
    assert!(f.base.flag_e8());
    assert_eq!(s.sent_ids(), vec![MSG_BEGIN_STRIKE]);
}

/// Behaviour: the monthly update ends the city strike when no station strikes any more. Why: the original ends it after a change leaving zero strikers.
#[test]
fn monthly_ends_city_strike() {
    let s = Setup::new();
    let f = fire(&s);
    station(&f).u32_prop(PROP_STRIKE_START_DAY, 100);
    f.base.put_flag_e8(true);
    f.base.put_value_ec(100);
    f.do_monthly_simulation();
    assert!(!f.base.flag_e8());
    assert_eq!(s.sent_ids(), vec![MSG_END_STRIKE]);
}

/// Behaviour: a month with no change posts nothing. Why: the original returns before touching the strike state when no station changed.
#[test]
fn monthly_without_change() {
    let s = Setup::new();
    let f = fire(&s);
    station(&f);
    constant_curve(&f.strike_curve, 0.0);
    f.do_monthly_simulation();
    assert!(s.sent_ids().is_empty());
}

const KEY: (u32, u32, u32) = (FIRE_PROTECTION_SIMULATOR_CLSID, 0, 1);

/// Behaviour: the fire record is version 3 and keeps the strike and coverage state over a reload. Why: the original writes the base state and the aircraft source after the version.
#[test]
fn save_round_trip() {
    let _s = Setup::new();
    let a = FireProtectionSimulator::new();
    a.base.put_flag_e8(true);
    a.base.put_value_ec(2_450_000);
    a.base.put_average_value(9.5);
    a.base.put_covered_fraction(0.75);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &3u16.to_le_bytes());
    assert_eq!(&rec[rec.len() - 4..], &0u32.to_le_bytes(), "no aircraft source");
    let b = FireProtectionSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.loaded.get());
    assert_eq!((b.base.flag_e8(), b.base.value_ec()), (true, 2_450_000));
    assert_eq!((b.base.average_value(), b.base.covered_fraction()), (9.5, 0.75));
}

/// Behaviour: a station count above 9,999,999 in the shared protection part fails the fire load. Why: the fire record starts with that part, so a broken one is a broken record.
#[test]
fn refused_station_count_in_the_base_fails_the_load() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*FireProtectionSimulator::new(), KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    // From the end: the null aircraft source, 29 bytes of base fields, then the station count.
    let at = rec.len() - 37;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    assert!(!seg.read(&*FireProtectionSimulator::new(), KEY.0, KEY.1, KEY.2));
}

/// Behaviour: a newer record is refused before anything is read. Why: the original returns false for versions above 3.
#[test]
fn newer_version_is_refused() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, 4u16.to_le_bytes().to_vec());
    let b = FireProtectionSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded.get());
}
