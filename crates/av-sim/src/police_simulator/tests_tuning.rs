//! Police tunables: built-in defaults, the shipped tuning exemplar and the reload message.

use super::tests_support::*;
use super::*;
use av_testkit::{Dat, Msg, World};

fn fresh(s: &Setup) -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    *p.base.city.borrow_mut() = Some(s.city.clone());
    p.read_simulator_tunable_values();
    p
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

/// Asserts bit-exact f32 equality: the expected literals are the exact f32 values the formulas produce.
fn exact(a: f32, b: f32) {
    assert_eq!(a.to_bits(), b.to_bits(), "{a} != {b}");
}

/// Behaviour: without a tuning exemplar the police sweep the city in a 40-day cycle over 2-cell tracts. Why: the original writes these constants before it looks for the exemplar.
#[test]
fn default_tract_and_cycle() {
    let s = Setup::new();
    let p = fresh(&s);
    assert_eq!((p.base.tract_size(), p.base.cycle_days()), (2, 40));
}

/// Behaviour: without the exemplar the jails may hold 110% of capacity, funding tops at 120%, 1% of prisoners are rehabilitated a month, strikes halve efficiency, last at most 10 days, end at 90% funding and a coverage above 16 arrests. Why: these are the original's built-in constants.
#[test]
fn default_scalar_tunables() {
    let s = Setup::new();
    let p = fresh(&s);
    exact(p.max_unjailed_ratio().0, 1.1);
    exact(p.max_funding().0, 1.2);
    exact(p.rehabilitation_rate().0, 0.01);
    exact(p.strike_efficiency().0, 0.5);
    exact(p.strike_end_funding().0, 0.9);
    exact(p.jailbreak_end().0, 0.5);
    assert_eq!((p.max_strike_days(), p.arrest_threshold()), (10, 16));
}

/// Behaviour: the default funding curves give 100% efficiency at 100% funding and cap at 110% from 120% funding. Why: the original builds both from the points (0,0), (100,100), (120,110).
#[test]
fn default_efficiency_curves() {
    let s = Setup::new();
    let p = fresh(&s);
    for which in [0, 1] {
        let st = p.st.borrow();
        let c = if which == 0 { &st.efficiency_curve } else { &st.jail_efficiency_curve };
        exact(c.get_output_value(0.0), 0.0);
        exact(c.get_output_value(50.0), 50.0);
        exact(c.get_output_value(110.0), 105.0);
        exact(c.get_output_value(200.0), 110.0);
    }
}

/// Behaviour: the default strike and jailbreak chances run from 20 at zero to 100 at 100. Why: the original fills both curves with the points (0,20) and (100,100).
#[test]
fn default_chance_curves() {
    let s = Setup::new();
    let p = fresh(&s);
    for which in [0, 1] {
        let st = p.st.borrow();
        let c = if which == 0 { &st.strike_curve } else { &st.jailbreak_curve };
        exact(c.get_output_value(0.0), 20.0);
        exact(c.get_output_value(50.0), 60.0);
        exact(c.get_output_value(100.0), 100.0);
    }
}

/// Behaviour: without the exemplar the escape fraction range is the raw 1.0 to 5.0. Why: the original stores those two floats as built-in values and only scales by 0.01 what it reads from the exemplar.
#[test]
fn default_escape_range_is_unscaled() {
    let s = Setup::new();
    let p = fresh(&s);
    exact(p.escape_min(), 1.0);
    exact(p.escape_max(), 5.0);
}

/// Behaviour: the shipped tuning exemplar sets 120% maximum funding, 10% monthly rehabilitation, 20% efficiency on strike, 548 strike days, strikes ending at 90% funding and an arrest threshold of 20. Why: the original overrides its defaults with the exemplar's percentages and integers.
#[test]
fn shipped_exemplar_scalars() {
    let Some(s) = shipped() else { return };
    let p = fresh(&s);
    // The exemplar stores whole percentages and the original scales each by the f32 constant 0.01
    // (bits 0x3c23d70a), so the exact results are one ulp below the nearest decimal for 120, 10, 20 and 80.
    exact(p.max_funding().0, f32::from_bits(0x3f99_9999));
    exact(p.rehabilitation_rate().0, f32::from_bits(0x3dcc_cccc));
    exact(p.strike_efficiency().0, f32::from_bits(0x3e4c_cccc));
    exact(p.strike_end_funding().0, 0.9);
    exact(p.jailbreak_end().0, f32::from_bits(0x3f4c_cccc));
    assert_eq!((p.max_strike_days(), p.arrest_threshold()), (548, 20));
}

/// Behaviour: the shipped exemplar has no unjailed ratio, so the built-in 110% stays. Why: the original keeps a value when the property is missing.
#[test]
fn shipped_exemplar_keeps_missing_ratio() {
    let Some(s) = shipped() else { return };
    exact(fresh(&s).max_unjailed_ratio().0, 1.1);
}

/// Behaviour: with the shipped data between 10% and 50% of prisoners escape a jailbreak. Why: the exemplar stores the percentages (10, 50) and the original multiplies each by 0.01.
#[test]
fn shipped_escape_range_is_a_fraction() {
    let Some(s) = shipped() else { return };
    let p = fresh(&s);
    // 10 * 0.01f32 is one ulp below 0.1f32; 50 * 0.01f32 is exactly 0.5.
    exact(p.escape_min(), f32::from_bits(0x3dcc_cccc));
    exact(p.escape_max(), 0.5);
}

/// Behaviour: with the shipped data strikes are certain at no funding and impossible from 70% funding. Why: the exemplar's strike curve is (0,100), (25,25), (50,10), (70,0).
#[test]
fn shipped_strike_curve() {
    let Some(s) = shipped() else { return };
    let p = fresh(&s);
    let st = p.st.borrow();
    let c = &st.strike_curve;
    exact(c.get_output_value(0.0), 100.0);
    exact(c.get_output_value(25.0), 25.0);
    exact(c.get_output_value(60.0), 5.0);
    exact(c.get_output_value(100.0), 0.0);
}

/// Behaviour: with the shipped data a jail keeps half its efficiency at 10% funding. Why: the exemplar's jail curve starts (0,0), (10,50), (100,100).
#[test]
fn shipped_jail_efficiency_curve() {
    let Some(s) = shipped() else { return };
    let p = fresh(&s);
    let st = p.st.borrow();
    let c = &st.jail_efficiency_curve;
    exact(c.get_output_value(10.0), 50.0);
    exact(c.get_output_value(55.0), 75.0);
    exact(c.get_output_value(120.0), 110.0);
}

/// Behaviour: with the shipped data there is no jailbreak risk up to 80% occupancy and certainty at 100%. Why: the exemplar's jailbreak curve is (0,0), (80,0), (90,10), (100,100).
#[test]
fn shipped_jailbreak_curve() {
    let Some(s) = shipped() else { return };
    let p = fresh(&s);
    let st = p.st.borrow();
    let c = &st.jailbreak_curve;
    exact(c.get_output_value(80.0), 0.0);
    exact(c.get_output_value(95.0), 55.0);
    exact(c.get_output_value(100.0), 100.0);
}

fn tuning_message(d1: u32, d2: u32) -> MessageRef {
    Msg::new().data(1, u64::from(d1)).data(2, u64::from(d2)).message(0xc53d_10aa)
}

/// Behaviour: when the police tuning exemplar changes, the tunables are loaded again. Why: the original reloads on the change message carrying the exemplar's group and instance.
#[test]
fn tuning_change_reloads() {
    let s = Setup::new();
    let p = fresh(&s);
    p.set_max_strike_days(99);
    assert!(p.do_message(&tuning_message(0xe7e2_c2db, 0x28df_cf89)));
    assert_eq!(p.max_strike_days(), 10);
}

/// Behaviour: a change to another exemplar leaves the tunables alone. Why: the original compares both data words before reloading.
#[test]
fn tuning_change_of_another_exemplar_is_ignored() {
    let s = Setup::new();
    let p = fresh(&s);
    p.set_max_strike_days(99);
    assert!(p.do_message(&tuning_message(0xe7e2_c2db, 0x68f5_524a)));
    assert!(p.do_message(&tuning_message(0, 0x28df_cf89)));
    assert_eq!(p.max_strike_days(), 99);
}
