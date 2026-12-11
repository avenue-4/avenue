//! Fire disaster instance bookkeeping: the cause, the phase, the fire list, the toast list and the extinguish schedule.
use super::*;
use crate::fire_occupant::FireOccupant;
use av_testkit::FakeOccupant;

fn target_at(x: i32, z: i32) -> Rc<dyn OccupantInterface> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, x, z)
}

/// A fire burning on the building at cell (x, z).
fn fire_on(x: i32, z: i32) -> (FireRef, Rc<dyn OccupantInterface>) {
    let f = FireOccupant::new();
    let t = target_at(x, z);
    f.test_put_target(Some(t.clone()));
    let f: FireRef = f;
    (f, t)
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

/// Behaviour: a new fire instance has no fires, phase 0, no damage and no cost. Why: the constructor zeroes the counters and lists.
#[test]
fn new_instance_is_empty() {
    let i = DisasterInstanceFire::new();
    assert_eq!(i.get_fire_count_impl(), 0);
    assert_eq!(i.get_phase_impl(), 0);
    assert_eq!((i.get_damaged_occupants_count(), i.get_cost()), (0, 0));
    assert_eq!(i.get_cause_impl(), 0);
    assert!(i.toast_list.borrow().is_empty());
}

/// Behaviour: the fire disaster always reports the same id. Why: `GetID` returns the constant 0x621cda33.
#[test]
fn id_is_fixed() {
    let i = DisasterInstanceFire::new();
    assert_eq!(i.get_id_impl().cast_unsigned(), 0x621c_da33);
    assert_eq!(FIRE_DISASTER_ID, 0x621c_da33);
}

/// Behaviour: the fire has no single location. Why: `GetLocation` returns false and leaves the outputs alone.
#[test]
fn location_is_never_reported() {
    let i = DisasterInstanceFire::new();
    let (mut x, mut z) = (11, 22);
    assert!(!i.get_location_impl(&mut x, &mut z));
    assert_eq!((x, z), (11, 22));
}

/// Behaviour: the first cause set is kept and returned. Why: `SetCause` stores the cause only when none is set.
#[test]
fn first_cause_sticks() {
    let i = DisasterInstanceFire::new();
    assert_eq!(i.set_cause_impl(5), 5);
    assert_eq!(i.get_cause_impl(), 5);
}

/// Behaviour: a second cause does not replace the first. Why: `SetCause` returns the existing cause when it is not zero.
#[test]
fn second_cause_is_ignored() {
    let i = DisasterInstanceFire::new();
    i.set_cause_impl(5);
    assert_eq!(i.set_cause_impl(9), 5);
    assert_eq!(i.get_cause_impl(), 5);
}

/// Behaviour: setting cause zero leaves the next cause free to be set. Why: zero is the "no cause" value, so SetCause(0) stores zero and a later call can still store.
#[test]
fn zero_cause_leaves_slot_free() {
    let i = DisasterInstanceFire::new();
    assert_eq!(i.set_cause_impl(0), 0);
    assert_eq!(i.set_cause_impl(3), 3);
}

/// Behaviour: setting the phase it already has sends nothing and changes nothing. Why: `SetPhase` returns when the phase is unchanged, before it builds a message.
#[test]
fn set_phase_same_value_is_noop() {
    let i = DisasterInstanceFire::new();
    i.set_phase(0);
    assert_eq!(i.get_phase_impl(), 0);
}

/// Behaviour: setting the severity it already has sends nothing. Why: `SetSeverity` returns when the value is unchanged, before it builds a message.
#[test]
fn set_severity_same_value_is_noop() {
    let i = DisasterInstanceFire::new();
    i.set_severity(0);
    assert_eq!(i.st.borrow().severity, 0);
}

/// Behaviour: with no fires and no fire in progress the phase update does nothing. Why: `UpdatePhase` returns when the list is empty and the phase is not 1.
#[test]
fn update_phase_idle_without_fires() {
    let i = DisasterInstanceFire::new();
    i.st.borrow_mut().families.insert(7);
    i.update_phase();
    assert_eq!(i.get_phase_impl(), 0);
    assert_eq!(i.st.borrow().families.len(), 1);
}

/// Behaviour: with fires present and the phase already 1 the phase update does nothing. Why: `UpdatePhase` returns early when fires exist and the disaster is already in phase 1.
#[test]
fn update_phase_in_progress_keeps_cause() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(1, 1);
    i.fires.borrow_mut().push(f);
    i.st.borrow_mut().phase = 1;
    i.set_cause_impl(4);
    i.update_phase();
    assert_eq!((i.get_phase_impl(), i.get_cause_impl()), (1, 4));
}

/// Behaviour: the fire count is the length of the fire list. Why: `GetFireCount` returns the count of the list the instance keeps.
#[test]
fn fire_count_follows_list() {
    let i = DisasterInstanceFire::new();
    for k in 0..3 {
        let (f, _t) = fire_on(k, 0);
        i.fires.borrow_mut().push(f);
    }
    assert_eq!(i.get_fire_count_impl(), 3);
}

/// Behaviour: an empty city has no fire in any rectangle. Why: `GetFireCountInCellRect` returns 0 at once when there are no fires.
#[test]
fn rect_count_empty_is_zero() {
    let i = DisasterInstanceFire::new();
    assert_eq!(i.get_fire_count_in_cell_rect_impl(&rect(0, 0, 255, 255)), 0);
}

/// Behaviour: a rectangle that contains a fire's cell counts it. Why: `GetFireCountInCellRect` counts each fire whose bounding cells overlap the rectangle.
#[test]
fn rect_count_counts_overlapping_fires() {
    let i = DisasterInstanceFire::new();
    let (f1, _t1) = fire_on(3, 4);
    let (f2, _t2) = fire_on(10, 10);
    i.fires.borrow_mut().extend([f1, f2]);
    assert_eq!(i.get_fire_count_in_cell_rect_impl(&rect(0, 0, 5, 5)), 1);
    assert_eq!(i.get_fire_count_in_cell_rect_impl(&rect(0, 0, 20, 20)), 2);
}

/// Behaviour: a rectangle's edge cells count as inside. Why: the overlap test is inclusive on all four edges.
#[test]
fn rect_count_edges_are_inclusive() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(3, 4);
    i.fires.borrow_mut().push(f);
    for r in [rect(3, 4, 3, 4), rect(0, 0, 3, 4), rect(3, 4, 9, 9), rect(3, 0, 3, 9), rect(0, 4, 9, 4)] {
        assert_eq!(i.get_fire_count_in_cell_rect_impl(&r), 1, "{r:?}");
    }
}

/// Behaviour: a rectangle next to a fire's cell does not count it. Why: one cell past any edge fails the overlap test.
#[test]
fn rect_count_excludes_neighbours() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(3, 4);
    i.fires.borrow_mut().push(f);
    for r in [rect(0, 0, 2, 9), rect(4, 0, 9, 9), rect(0, 0, 9, 3), rect(0, 5, 9, 9)] {
        assert_eq!(i.get_fire_count_in_cell_rect_impl(&r), 0, "{r:?}");
    }
}

/// Behaviour: a fire on a given building is found by that building. Why: the occupant lookups return the first fire whose target is the occupant.
#[test]
fn fire_of_target_finds_the_matching_fire() {
    let i = DisasterInstanceFire::new();
    let (f1, t1) = fire_on(1, 1);
    let (f2, t2) = fire_on(2, 2);
    i.fires.borrow_mut().extend([f1.clone(), f2.clone()]);
    assert!(Rc::ptr_eq(&i.fire_of_target(Some(&t2)).unwrap(), &f2));
    assert!(Rc::ptr_eq(&i.fire_of_target(Some(&t1)).unwrap(), &f1));
}

/// Behaviour: a building that is not burning has no fire. Why: the lookup finds nothing when no fire has that target.
#[test]
fn fire_of_target_unknown_building_is_none() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(1, 1);
    i.fires.borrow_mut().push(f);
    assert!(i.fire_of_target(Some(&target_at(1, 1))).is_none());
}

/// Behaviour: extinguishing a building that is not burning does nothing and reports false. Why: `ExtinguishFire` returns 0 when it is given no fire.
#[test]
fn extinguish_occ_without_fire_is_false() {
    let i = DisasterInstanceFire::new();
    assert!(!i.extinguish_occ(Some(&target_at(5, 5))));
}

/// Behaviour: burning down a building that is not burning reports false. Why: `BurnDownFire` returns 0 when it is given no fire.
#[test]
fn burn_down_occ_without_fire_is_false() {
    let i = DisasterInstanceFire::new();
    assert!(!i.burn_down_occ(Some(&target_at(5, 5))));
}

/// Behaviour: extinguishing a fire gives it a delay below 4 seconds on top of the elapsed time. Why: `ExtinguishFire` schedules the elapsed time plus a random value below 4000.
#[test]
fn extinguish_fire_schedules_within_four_seconds() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(1, 1);
    assert!(i.extinguish_fire(Some(&f)));
    let at = f.extinguishing();
    assert!((0..4000).contains(&at), "{at}");
}

/// Behaviour: a fire that is already going out keeps its schedule. Why: `ExtinguishFire` returns true without drawing a new time when the fire already has one.
#[test]
fn extinguish_fire_already_going_out_is_untouched() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(1, 1);
    f.extinguish_at(777);
    assert!(i.extinguish_fire(Some(&f)));
    assert_eq!(f.extinguishing(), 777);
}

/// Behaviour: extinguishing no fire reports false. Why: `ExtinguishFire` returns 0 for a null fire.
#[test]
fn extinguish_fire_none_is_false() {
    let i = DisasterInstanceFire::new();
    assert!(!i.extinguish_fire(None));
    assert!(!i.burn_down_fire(None));
}

/// Behaviour: each occupant added to the toast list stays in it once. Why: `AddToToastList` inserts the occupant at a random place and the list grows by one.
#[test]
fn toast_list_grows_by_one_each() {
    let i = DisasterInstanceFire::new();
    let occs: Vec<_> = (0..6).map(|k| target_at(k, 0)).collect();
    for (n, o) in occs.iter().enumerate() {
        i.add_to_toast_list(o);
        assert_eq!(i.toast_list.borrow().len(), n + 1);
    }
    for o in &occs {
        assert_eq!(i.toast_list.borrow().iter().filter(|x| Rc::ptr_eq(x, o)).count(), 1);
    }
}

/// Behaviour: the first occupant in an empty toast list goes in as the only entry. Why: `AddToToastList` inserts at the list's only position when it is empty.
#[test]
fn toast_list_first_entry() {
    let i = DisasterInstanceFire::new();
    let o = target_at(0, 0);
    i.add_to_toast_list(&o);
    assert!(Rc::ptr_eq(&i.toast_list.borrow()[0], &o));
}

/// Behaviour: processing an empty toast list does nothing. Why: `ProcessToastList` returns as soon as the list has no front entry.
#[test]
fn process_empty_toast_list_is_noop() {
    let i = DisasterInstanceFire::new();
    i.process_toast_list();
    assert!(i.toast_list.borrow().is_empty());
}

/// Behaviour: dropping the instance's lists empties the fires and the family set. Why: the destructor clears the fire set, the toast list and the fire list.
#[test]
fn drop_d2_clears_lists() {
    let i = DisasterInstanceFire::new();
    let (f, _t) = fire_on(1, 1);
    i.fires.borrow_mut().push(f);
    i.st.borrow_mut().families.insert(3);
    i.add_to_toast_list(&target_at(2, 2));
    i.drop_d2();
    assert!(i.fires.borrow().is_empty() && i.st.borrow().families.is_empty() && i.toast_list.borrow().is_empty());
}

/// Behaviour: the fire manager has no fire instance until one is added. Why: `GetFireInstance` returns nothing when the manager's instance list is empty.
#[test]
fn manager_without_instances_has_no_fire_instance() {
    let m = DisasterManagerFire::new();
    assert!(m.get_fire_instance_impl().is_none());
}

/// Behaviour: rounding goes to the nearest whole number, halves to the even one, for negatives too. Why: the original adds and subtracts 1.5 * 2^23, which rounds in the hardware's nearest-even mode.
#[test]
fn magic_round_ties_go_to_even() {
    assert_eq!(magic_round(0.4), 0);
    assert_eq!(magic_round(2.5), 2);
    assert_eq!(magic_round(3.5), 4);
    assert_eq!(magic_round(-1.5), -2);
    assert_eq!(magic_round(-0.6), -1);
}

/// Behaviour: the plain state is `Send + Sync`. Why: COM handles and fire references stay outside it.
#[test]
fn fire_state_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<FireState>();
}

/// Behaviour: a new fire state is zeroed with a 4-unit timer and empty vectors. Why: the constructor zeroes every field and creates the timer in units of 4.
#[test]
fn fire_state_defaults_match_the_constructor() {
    let i = DisasterInstanceFire::new();
    let st = i.st.borrow();
    assert_eq!((st.cells_x, st.cells_z, st.phase, st.severity, st.cause, st.cost), (0, 0, 0, 0, 0, 0));
    assert!(!st.tutorial && !st.inited);
    assert_eq!(st.timer.units, 4);
    assert!(st.stage_thresholds.is_empty() && st.spread_chance.is_empty() && st.spread_radius.is_empty());
    assert!(st.families.is_empty());
}

/// Behaviour: the accessors round-trip and can be called back to back without a borrow panic. Why: no guard outlives its expression.
#[test]
fn fire_state_accessors_round_trip_without_borrow_panics() {
    let i = DisasterInstanceFire::new();
    i.st.borrow_mut().families.insert(7);
    let c = i.st.borrow().cost;
    i.st.borrow_mut().cost = c + 5;
    assert_eq!(i.get_cost(), 5);
    assert!(i.st.borrow().families.contains(&7));
    i.st.borrow_mut().stage_thresholds = vec![1, 2, 3, 4, 5];
    assert_eq!(i.st.borrow().stage_thresholds.len(), 5);
    let _ = i.st.borrow_mut().random.random_uint32_uniform(10);
    assert!(i.elapsed() < 1000);
}
