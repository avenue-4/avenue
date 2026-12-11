//! Plant efficiency, ageing, destruction and the per-plant queries.
use super::tests_support::*;
use super::*;

/// Behaviour: plant output follows its local funding. Why: output is the maximum times the funding curve (percent) times the condition, truncated.
#[test]
fn output_follows_funding() {
    let r = Rig::new();
    let p = plant(4, 4, 1000, 1).dynamic();
    for (funding, out) in [(0.0, 0), (0.5, 500), (1.0, 1000), (1.2, 1100)] {
        r.budget.local_funding.set(funding);
        assert_eq!(r.sim.get_current_power_produced(Some(&p)), out, "funding {funding}");
    }
}

/// Behaviour: a plant without a budget item is idle, and so is a missing occupant. Why: efficiency is 0 when the budget has no item for the occupant.
#[test]
fn no_budget_item_means_no_output() {
    let r = Rig::new();
    r.budget.has_item.set(false);
    let p = plant(4, 4, 1000, 1).dynamic();
    assert_eq!(r.sim.get_current_power_produced(Some(&p)), 0);
    assert_eq!(r.sim.get_current_power_produced(None), 0);
}

/// Behaviour: an old plant produces less. Why: the condition curve is evaluated at the plant's age; without a curve the condition is 0.
#[test]
fn condition_curve_follows_age() {
    let r = Rig::new();
    let p = plant(4, 4, 1000, 1);
    p.floats(PROP_PLANT_CONDITION_CURVE, &[0.0, 1.0, 1.0, 0.5]);
    p.f32(PROP_PLANT_AGE, 1.0);
    assert_eq!(r.sim.get_current_power_produced(Some(&p.dynamic())), 500);
    let bare = building(4, 4, 0, 1000).dynamic();
    assert_eq!(PowerSimulatorInterface::get_current_plant_condition_percent(&*r.sim, Some(&bare)), 0.0);
}

fn aging_plant(current: i32, distress: f32, destroy: f32) -> Rc<Occ> {
    let p = plant(4, 4, 1000, 5);
    p.f32(PROP_PLANT_AGE, 0.0);
    p.f32(PROP_PLANT_AGE_RATE, 0.25);
    p.i32(PROP_CURRENT_POWER_PRODUCED, current);
    p.f32(PROP_PLANT_DISTRESS_AGE, distress);
    p.f32(PROP_PLANT_DESTROY_AGE, destroy);
    p
}

/// Behaviour: a plant gains age every month and an overloaded one is counted. Why: with the flat default curves the age grows by the wear rate; a load above 1.0 counts as overworked.
#[test]
fn ageing_adds_wear_and_counts_overload() {
    let r = Rig::new();
    let p = aging_plant(1500, 99.0, 99.0);
    r.sim.age_power_plant(&p.dynamic());
    assert_eq!(p.read_f32(PROP_PLANT_AGE), Some(0.25));
    assert_eq!(r.sim.overworked_power_plant_count(), 1);
    assert_eq!(r.sim.aged_power_plant_count(), 0);
}

/// Behaviour: a plant running exactly at capacity is not overworked, and from 0.8 it counts as aged. Why: the overload test is strictly above 1.0 and the aged test is at least 0.8.
#[test]
fn full_load_is_not_overload_and_old_plants_are_counted() {
    let r = Rig::new();
    let p = aging_plant(1000, 99.0, 99.0);
    p.f32(PROP_PLANT_AGE, 0.75);
    r.sim.age_power_plant(&p.dynamic());
    assert_eq!(r.sim.overworked_power_plant_count(), 0);
    assert_eq!(r.sim.aged_power_plant_count(), 1);
}

/// Behaviour: a plant past its failure age shows distress. Why: the distressed count rises and the lot's condition becomes 2.
#[test]
fn failing_plant_is_distressed() {
    let r = Rig::new();
    let lot = Rc::new(Lot::default());
    *r.lots.lot.borrow_mut() = Some(lot.clone());
    r.sim.age_power_plant(&aging_plant(0, 0.25, 99.0).dynamic());
    assert_eq!(r.sim.distressed_power_plant_count(), 1);
    assert_eq!(lot.condition.get(), 2);
    assert_eq!(*r.lots.asked.borrow(), vec![(4, 4)]);
    assert!(r.demolisher.calls.borrow().is_empty());
}

/// Behaviour: a nuclear plant past its destruction age blows up and contaminates. Why: the lot is demolished with the destruction type plus 0x300, radiation is added, and type 5 posts its own message.
#[test]
fn worn_out_nuclear_plant_is_destroyed() {
    let r = Rig::new();
    *r.lots.lot.borrow_mut() = Some(Rc::new(Lot::default()));
    let p = aging_plant(0, 0.1, 0.25);
    p.u32(PROP_PLANT_DESTROY_TYPE, 1);
    p.f32(PROP_PLANT_RADIATION, 12.0);
    p.f32(PROP_PLANT_RADIATION_2, 3.0);
    r.sim.age_power_plant(&p.dynamic());
    assert_eq!(*r.demolisher.calls.borrow(), vec![(1, 0x301)]);
    assert_eq!(*r.pollution.radiation.borrow(), vec![(3.0, 12.0)]);
    assert!(r.world.sent().iter().any(|m| m.id == MSG_PLANT_TYPE5_DESTROYED));
    assert_eq!(r.sim.distressed_power_plant_count(), 0);
}

/// Behaviour: a plant with no destruction type only fails. Why: demolition needs a non-zero type; otherwise the failure age applies.
#[test]
fn worn_plant_without_destroy_type_only_fails() {
    let r = Rig::new();
    *r.lots.lot.borrow_mut() = Some(Rc::new(Lot::default()));
    r.sim.age_power_plant(&aging_plant(0, 0.1, 0.25).dynamic());
    assert!(r.demolisher.calls.borrow().is_empty());
    assert_eq!(r.sim.distressed_power_plant_count(), 1);
}

/// Behaviour: the monthly ageing pass recounts the plant warnings. Why: when ageing is pending the three counters are zeroed and each plant is aged once.
#[test]
fn ageing_pass_recounts() {
    let r = Rig::new();
    r.sim.set_idle_state(1);
    r.sim.set_needs_aging(1);
    r.sim.set_overworked_power_plant_count(7);
    r.sim.set_aged_power_plant_count(7);
    r.sim.set_distressed_power_plant_count(7);
    let p = aging_plant(1500, 99.0, 99.0);
    r.add_plant(&p, 2);
    r.sim.do_idle(0);
    assert_eq!(PowerSimulatorInterface::get_overworked_power_plant_count(&*r.sim), 1);
    assert_eq!(PowerSimulatorInterface::get_aged_power_plant_count(&*r.sim), 0);
    assert_eq!(PowerSimulatorInterface::get_distressed_power_plant_count(&*r.sim), 0);
    assert_eq!(r.sim.needs_aging(), 0);
}

/// Behaviour: the advisor finds the most worn plant. Why: the ratio is age over the larger of the failure and destruction ages, reported as a truncated percentage.
#[test]
fn find_power_plants_reports_the_most_worn() {
    let r = Rig::new();
    r.budget.has_item.set(false);
    let young = aging_plant(0, 2.0, 4.0);
    young.f32(PROP_PLANT_AGE, 1.0);
    let old = aging_plant(0, 2.0, 4.0);
    old.f32(PROP_PLANT_AGE, 3.0);
    r.add_plant(&young, 0);
    r.add_plant(&old, 0);
    let (mut least, mut worn) = (None, None);
    let (mut funding, mut percent) = (Percentage(9.0), -1);
    PowerSimulatorInterface::find_power_plants(&*r.sim, &mut least, &mut funding, &mut worn, &mut percent);
    assert_eq!(percent, 75);
    assert!(worn.is_some_and(|w| same_object(&w, &old.dynamic())));
    assert!(least.is_none());
    assert_eq!(funding.0, 9.0, "no locally funded plant leaves the output alone");
}

/// Behaviour: a lot counts as powered if it has power or does not need it. Why: without a lot the answer is no.
#[test]
fn occupant_power_status() {
    let r = Rig::new();
    let o = building(4, 4, 10, 0).dynamic();
    assert!(!PowerSimulatorInterface::is_occupant_powered(&*r.sim, Some(&o)));
    let lot = Rc::new(Lot::default());
    lot.needs_power.set(true);
    *r.lots.lot.borrow_mut() = Some(lot.clone());
    assert!(!PowerSimulatorInterface::is_occupant_powered(&*r.sim, Some(&o)));
    lot.has_power.set(true);
    assert!(PowerSimulatorInterface::is_occupant_powered(&*r.sim, Some(&o)));
    lot.has_power.set(false);
    lot.needs_power.set(false);
    assert!(PowerSimulatorInterface::is_occupant_powered(&*r.sim, Some(&o)));
}

/// Behaviour: the query window shows consumption and production only for buildings that have them. Why: each query answers false when its property is missing.
#[test]
fn occupant_power_queries() {
    let r = Rig::new();
    let house = building(4, 4, 25, 0).dynamic();
    let station = plant(5, 5, 1000, 1);
    station.i32(PROP_CURRENT_POWER_PRODUCED, 400);
    let station = station.dynamic();
    let (mut a, mut b) = (0u32, 0u32);
    assert!(PowerSimulatorInterface::get_occupant_power_consumed(&*r.sim, Some(&house), &mut a));
    assert_eq!(a, 25);
    assert!(!PowerSimulatorInterface::get_occupant_power_produced(&*r.sim, Some(&house), &mut a, &mut b));
    assert!(!PowerSimulatorInterface::get_occupant_power_consumed(&*r.sim, Some(&station), &mut a));
    assert!(PowerSimulatorInterface::get_occupant_power_produced(&*r.sim, Some(&station), &mut a, &mut b));
    assert_eq!((a, b), (1000, 400));
}

/// Behaviour: a plant's funding slider writes to its department. Why: the call is refused without a budget item.
#[test]
fn plant_funding_slider() {
    let r = Rig::new();
    let p = plant(4, 4, 1000, 1).dynamic();
    assert!(PowerSimulatorInterface::set_power_plant_funding_percentage(&*r.sim, Some(&p), &Percentage(0.5)));
    assert_eq!(*r.dept.local_percent.borrow(), vec![0.5]);
    r.budget.has_item.set(false);
    let mut out = Percentage(7.0);
    assert!(!PowerSimulatorInterface::get_power_plant_funding_percentage(&*r.sim, Some(&p), &mut out));
    assert!(!PowerSimulatorInterface::set_power_plant_funding_percentage(&*r.sim, Some(&p), &out));
    assert_eq!(out.0, 7.0);
}
