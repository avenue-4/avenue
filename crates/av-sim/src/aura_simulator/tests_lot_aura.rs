//! A lot's base aura and the effect of tax changes on it.

use super::tests_support::*;
use super::*;
use av_testkit::World;
use av_testkit::api::{FakeBudgetSimulatorInterface, FakeLandValueSimulatorInterface};
use std::cell::Cell;

struct Taxes(Cell<f32>);
impl Object for Taxes {}
impl FakeBudgetSimulatorInterface for Taxes {
    fn get_tax_rate(&self, i: i32) -> f32 {
        if i == 0 { self.0.get() } else { 7.0 }
    }
}

struct LandValue {
    asked: Cell<(i32, i32)>,
}
impl Object for LandValue {}
impl FakeLandValueSimulatorInterface for LandValue {
    fn get_land_value_type(&self, x: i32, z: i32) -> i32 {
        self.asked.set((x, z));
        3
    }
}

/// Behaviour: an empty lot has no aura. Why: the original returns the -128 mark for a lot without a building.
#[test]
fn lot_without_building_has_no_aura() {
    set_base_auras(40, 40, 40);
    let s = AuraSimulator::new();
    let lot = Lot { building: false, pops: vec![(0x1010, 5)], ..Lot::default() };
    assert_eq!(s.get_lot_base_aura(&lot).trunc::<i8>(), -128);
}

/// Behaviour: a mixed lot takes the population-weighted average aura. Why: the original sums aura times population and divides by the total population with integer division.
#[test]
fn mixed_lot_averages_by_population() {
    set_base_auras(40, 100, 0);
    let s = AuraSimulator::new();
    let lot = Lot { pops: vec![(0x1010, 3), (0x1020, 1)], ..Lot::default() };
    assert_eq!(s.get_lot_base_aura(&lot), 55);
}

/// Behaviour: a developer type outside the table counts as zero aura but still dilutes; alone it gives no aura. Why: the original uses aura 0 for it and only table rows mark the lot as known.
#[test]
fn unknown_developer_types_dilute_but_do_not_count_alone() {
    set_base_auras(40, 0, 0);
    let s = AuraSimulator::new();
    let lot = Lot { pops: vec![(0x1010, 2), (0x9999, 2)], ..Lot::default() };
    assert_eq!(s.get_lot_base_aura(&lot), 20);
    let lot = Lot { pops: vec![(0x9999, 2)], ..Lot::default() };
    assert_eq!(s.get_lot_base_aura(&lot).trunc::<i8>(), -128);
}

/// Behaviour: the lot aura stays inside the byte range. Why: the original clamps the average to -127..127.
#[test]
fn lot_aura_is_clamped() {
    let s = AuraSimulator::new();
    let lot = Lot { pops: vec![(0x1010, 2)], ..Lot::default() };
    set_base_auras(300, 0, 0);
    assert_eq!(s.get_lot_base_aura(&lot), 127);
    set_base_auras(-300, 0, 0);
    assert_eq!(s.get_lot_base_aura(&lot), -127);
}

/// Behaviour: land value above the lot's wealth raises its aura. Why: the original samples the land value type at the lot's center cell and adds the curve of (land value - wealth).
#[test]
fn land_value_relative_to_wealth_adjusts_the_aura() {
    set_base_auras(40, 0, 0);
    let lv = Rc::new(LandValue { asked: Cell::new((-1, -1)) });
    let _w = World::builder().land_value_sim(lv.clone()).build();
    let s = AuraSimulator::new();
    s.st.borrow_mut().land_value_curve = Some(Box::new(curve(&[(-3.0, -30.0), (3.0, 30.0)])));
    let rect = GridRect { x1: 2, y1: 4, x2: 5, y2: 4 };
    let lot = Lot { pops: vec![(0x1010, 1)], wealth: 1, rect, ..Lot::default() };
    assert_eq!(s.get_lot_base_aura(&lot), 60);
    assert_eq!(lv.asked.get(), (3, 4));
}

/// Behaviour: the first tax pass only remembers the rates. Why: a stored rate of -1 means none yet, so the original stores the current rate and leaves the aura at its base.
#[test]
fn first_tax_pass_only_stores_rates() {
    set_base_auras(40, 50, 60);
    let taxes = Rc::new(Taxes(Cell::new(9.0)));
    let _w = World::builder().budget_sim(taxes).build();
    let s = AuraSimulator::new();
    s.st.borrow_mut().tax_curve = Some(Box::new(curve(&[(0.0, 100.0)])));
    s.compute_tax_rate_change_effect();
    assert_eq!(s.st.borrow().tax_rates[0], 9.0);
    assert_eq!(s.st.borrow().tax_rates[11], 7.0);
    assert_eq!((current_aura(0), current_aura(1), current_aura(2)), (40, 50, 60));
}

/// Behaviour: a residential tax change moves only the residential aura, measured from the first rate seen. Why: the original adds the curve of the difference to rows with that tax index and never updates the stored rate.
#[test]
fn tax_change_moves_only_the_matching_row() {
    set_base_auras(40, 50, 60);
    let taxes = Rc::new(Taxes(Cell::new(9.0)));
    let _w = World::builder().budget_sim(taxes.clone()).build();
    let s = AuraSimulator::new();
    s.st.borrow_mut().tax_curve = Some(Box::new(curve(&[(-10.0, 50.0), (10.0, -50.0)])));
    s.compute_tax_rate_change_effect();
    taxes.0.set(11.0);
    s.compute_tax_rate_change_effect();
    assert_eq!((current_aura(0), current_aura(1), current_aura(2)), (30, 50, 60));
    assert_eq!(s.st.borrow().tax_rates[0], 9.0);
    s.compute_tax_rate_change_effect();
    assert_eq!(current_aura(0), 30);
    taxes.0.set(9.0);
    s.compute_tax_rate_change_effect();
    assert_eq!(current_aura(0), 40);
}

/// Behaviour: without a tax curve the table returns to its base values. Why: the original copies base to current first and then returns.
#[test]
fn without_a_tax_curve_auras_reset_to_base() {
    set_base_auras(40, 50, 60);
    THREAD_STATE.with(|tls| tls.developer_type_to_base_aura.borrow_mut()[1].current = 3);
    AuraSimulator::new().compute_tax_rate_change_effect();
    assert_eq!(current_aura(1), 50);
}
