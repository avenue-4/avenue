//! State bookkeeping of the My Sim dispatch: locations, flags and states with their change counter, destinations, model table, travel-group choice, stuck handling and the save round trip.
use super::*;
use av_testkit::{FakeOccupant, RamSegment, World};

fn key(t: u32, g: u32, i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: t, group_id: g, instance_id: i }
}

fn occupant_at(x: f32, z: f32) -> Rc<dyn OccupantInterface> {
    let o = FakeOccupant::at_cell(0, 0, 0);
    o.position.set([x, 0.0, z]);
    o.occupant()
}

fn cell_of(x: f32, z: f32) -> (i32, i32) {
    let mut l = Location::new();
    assert!(l.set_by_occupant(Some(&occupant_at(x, z))));
    (l.cell_x, l.cell_z)
}

/// Behaviour: a fresh location is unset: no occupant, world position (-16, -16), cells -1 and the in-city flag on. Why: the original constructor stores -16.0 twice, -1 in the four cell fields, 1 in the first flag and 0 elsewhere.
#[test]
fn a_new_location_is_unset() {
    let l = Location::new();
    assert!(l.occupant.is_none());
    assert_eq!((l.x, l.z), (-16.0, -16.0));
    assert_eq!((l.cell_x, l.cell_z, l.neighbor_city_x, l.neighbor_city_z), (-1, -1, -1, -1));
    assert_eq!((l.in_city, l.is_commute, l.dwell_time, l.deadline), (1, 0, 0, 0));
}

/// Behaviour: setting a cell puts the world position on the cell's corner, 16 m per cell. Why: the original stores the cell and shifts it left by 4 for the world coordinate.
#[test]
fn a_cell_position_sets_the_world_corner() {
    let mut l = Location::new();
    l.set_cell_position(3, 5);
    assert_eq!((l.cell_x, l.cell_z), (3, 5));
    assert_eq!((l.x, l.z), (48.0, 80.0));
}

/// Behaviour: a negative cell shifts the same way. Why: the original uses an arithmetic shift left by 4, so -2 becomes -32.
#[test]
fn a_negative_cell_position_keeps_its_sign() {
    let mut l = Location::new();
    l.set_cell_position(-2, -1);
    assert_eq!((l.x, l.z), (-32.0, -16.0));
}

/// Behaviour: marking a location as a commute sets only its second flag. Why: the original writes 1 to the byte after the in-city flag.
#[test]
fn set_by_commute_sets_the_second_flag() {
    let mut l = Location::new();
    assert!(l.set_by_commute());
    assert_eq!((l.in_city, l.is_commute), (1, 1));
}

/// Behaviour: a location taken from an occupant copies its position and floors it to a cell of 16 m. Why: the original multiplies by 0.0625 and floors with the magic-number rounding.
#[test]
fn a_location_from_an_occupant_floors_to_the_cell() {
    assert_eq!(cell_of(40.0, 100.0), (2, 6));
}

/// Behaviour: a position exactly on a cell boundary belongs to the cell it starts. Why: the original's rounding fix-up turns 16.0 / 16 = 1.0 into cell 1, not 0.
#[test]
fn a_boundary_position_belongs_to_the_next_cell() {
    assert_eq!(cell_of(16.0, 48.0), (1, 3));
    assert_eq!(cell_of(0.0, 0.0), (0, 0));
}

/// Behaviour: just below a boundary stays in the lower cell. Why: the floor of 15.9 / 16 is 0.
#[test]
fn just_below_a_boundary_stays_in_the_lower_cell() {
    assert_eq!(cell_of(15.9, 31.9), (0, 1));
}

/// Behaviour: a position west or north of the map floors toward minus infinity. Why: the original's rounding implements a floor, so -1.0 / 16 gives cell -1, not 0.
#[test]
fn a_negative_position_floors_downward() {
    assert_eq!(cell_of(-1.0, -17.0), (-1, -2));
}

/// Behaviour: the world position is copied from the occupant unchanged. Why: the original copies x and z from the occupant before computing the cells.
#[test]
fn the_world_position_is_the_occupants() {
    let mut l = Location::new();
    l.set_by_occupant(Some(&occupant_at(40.5, 100.25)));
    assert_eq!((l.x, l.z), (40.5, 100.25));
    assert!(l.occupant.is_some());
}

/// Behaviour: setting a location from no occupant resets everything to the unset state and succeeds. Why: the original releases the old occupant, copies the default block and returns 1 when the new occupant is null.
#[test]
fn setting_no_occupant_resets_the_location() {
    let mut l = Location::new();
    l.set_by_occupant(Some(&occupant_at(40.0, 100.0)));
    l.set_by_commute();
    assert!(l.set_by_occupant(None));
    assert!(l.occupant.is_none());
    assert_eq!((l.x, l.z, l.cell_x, l.cell_z), (-16.0, -16.0, -1, -1));
    assert_eq!((l.in_city, l.is_commute), (1, 0));
}

/// Behaviour: two locations are equal when flags, occupant and cells match, whatever their world positions and dwell times. Why: the original compares the first flag, occupant, second flag and four cell values only.
#[test]
fn equality_ignores_position_and_dwell() {
    let mut a = Location::new();
    let mut b = Location::new();
    a.set_cell_position(2, 3);
    b.set_cell_position(2, 3);
    b.x = 999.0;
    b.dwell_time = 7;
    b.deadline = 9;
    assert!(a.eq_loc(&b));
}

/// Behaviour: a different cell, flag or occupant makes two locations differ. Why: each is one of the compared fields of the original.
#[test]
fn equality_sees_cells_flags_and_occupants() {
    let mut a = Location::new();
    a.set_cell_position(2, 3);
    let mut b = a.clone();
    b.cell_z = 4;
    assert!(!a.eq_loc(&b));
    let mut c = a.clone();
    c.set_by_commute();
    assert!(!a.eq_loc(&c));
    let mut d = a.clone();
    d.in_city = 0;
    assert!(!a.eq_loc(&d));
    let mut e = a.clone();
    e.occupant = Some(occupant_at(1.0, 1.0));
    assert!(!a.eq_loc(&e));
}

/// Behaviour: a new dispatch starts with the original's tuning values and no state. Why: the constructor stores 10, 10, 5, 0, 5 for the travel parameters, -1 for the state and the previous state, 255 for the travel type and zero flags.
#[test]
fn a_new_dispatch_starts_with_the_original_defaults() {
    let d = MySimDispatch::new(None);
    assert_eq!(
        (d.param_near_dist(), d.param_far_dist(), d.param_wait_time(), d.param_min_dwell(), d.param_transit_wait()),
        (10, 10, 5, 0, 5)
    );
    assert_eq!((d.get_state(), d.previous_state(), d.get_travel_type()), (-1, -1, 255));
    assert_eq!((d.flags.get(), d.change_counter.get(), d.tracking_handle()), (0, 0, -1));
    assert_eq!(d.current_model_type(), -1);
    assert!(d.my_sim.borrow().is_none());
    assert!(d.destinations.borrow().is_empty());
}

/// Behaviour: the dispatch reports the class ID the saves use. Why: the original `GetCLSID` returns -876525964, which is 0xCBC14674.
#[test]
fn the_dispatch_class_id_matches_the_saves() {
    assert_eq!(MySimDispatch::new(None).get_gzclsid(), 0xcbc1_4674);
    assert_eq!((-876_525_964i32).cast_unsigned(), CLSID_MY_SIM_DISPATCH);
}

/// Behaviour: setting a flag changes the mask and counts one change. Why: the original ORs the mask in and, when the value differs, notifies and increments its change counter.
#[test]
fn setting_a_flag_counts_a_change() {
    let d = MySimDispatch::new(None);
    assert!(d.set_flags(0x40, true));
    assert_eq!(d.flags.get(), 0x40);
    assert_eq!(d.change_counter.get(), 1);
}

/// Behaviour: setting a flag that is already set counts nothing. Why: the original returns before notifying or counting when the old and new values are equal.
#[test]
fn setting_a_set_flag_counts_nothing() {
    let d = MySimDispatch::new(None);
    d.set_flags(0x40, true);
    assert!(d.set_flags(0x40, true));
    assert_eq!(d.change_counter.get(), 1);
}

/// Behaviour: clearing flags removes only the mask bits. Why: the original ANDs with the complement of the mask.
#[test]
fn clearing_flags_keeps_the_other_bits() {
    let d = MySimDispatch::new(None);
    d.set_flags(0x43, true);
    d.set_flags(0x02, false);
    assert_eq!(d.flags.get(), 0x41);
    assert_eq!(d.change_counter.get(), 2);
    assert!(d.check_flags(0x40));
    assert!(!d.check_flags(0x02));
    assert!(d.check_flags(0x42));
}

/// Behaviour: a state change remembers the old state and counts once. Why: the original copies the state to the previous-state field, stores the new one, notifies and increments the counter.
#[test]
fn a_state_change_remembers_the_previous_state() {
    let d = MySimDispatch::new(None);
    assert!(d.set_state(1));
    assert_eq!((d.previous_state(), d.get_state()), (-1, 1));
    assert_eq!(d.change_counter.get(), 1);
    d.set_state(2);
    assert_eq!((d.previous_state(), d.get_state()), (1, 2));
    assert_eq!(d.change_counter.get(), 2);
}

/// Behaviour: setting the state it already has counts nothing. Why: the original returns before notifying when the previous and new state are equal.
#[test]
fn repeating_a_state_counts_nothing() {
    let d = MySimDispatch::new(None);
    d.set_state(1);
    d.set_state(1);
    assert_eq!(d.change_counter.get(), 1);
}

/// Behaviour: entering state 3 also turns flag 2 on, counting both changes. Why: the original calls setFlags(2, 1) when the new state is 3, then counts the state change itself.
#[test]
fn entering_state_three_sets_flag_two() {
    let d = MySimDispatch::new(None);
    d.set_state(3);
    assert!(d.check_flags(2));
    assert_eq!(d.change_counter.get(), 2);
    d.set_state(3);
    assert_eq!(d.change_counter.get(), 2);
}

/// Behaviour: resetting the path empties the route and clears the path flags and indices, keeping other flags. Why: the original clears the route deque, clears flags 22528 (0x5800), and zeroes the leg end and route index.
#[test]
fn reset_path_clears_the_route_and_its_flags() {
    let d = MySimDispatch::new(None);
    d.route.borrow_mut().push_back(PathFinder_RouteData::new(1, 2, 3));
    d.set_flags(0x5800 | 0x40, true);
    d.put_leg_end(4);
    d.put_route_index(2);
    assert!(d.reset_path());
    assert!(d.route.borrow().is_empty());
    assert_eq!(d.flags.get(), 0x40);
    assert_eq!((d.leg_end(), d.route_index()), (0, 0));
}

/// Behaviour: destinations are appended in order by default. Why: the original pushes to the back of its deque unless bit 1 is set.
#[test]
fn destinations_append_to_the_back() {
    let d = MySimDispatch::new(None);
    let mut a = Location::new();
    a.set_cell_position(1, 1);
    let mut b = Location::new();
    b.set_cell_position(2, 2);
    assert!(d.add_destination_location(&a, 0));
    assert!(d.add_destination_location(&b, 0));
    let q = d.destinations.borrow();
    assert_eq!((q[0].cell_x, q[1].cell_x), (1, 2));
}

/// Behaviour: bit 1 puts a destination at the front. Why: the original pushes to the front when bit 1 is set.
#[test]
fn destinations_can_go_to_the_front() {
    let d = MySimDispatch::new(None);
    let mut a = Location::new();
    a.set_cell_position(1, 1);
    let mut b = Location::new();
    b.set_cell_position(2, 2);
    d.add_destination_location(&a, 0);
    d.add_destination_location(&b, 1);
    assert_eq!(d.destinations.borrow()[0].cell_x, 2);
}

/// Behaviour: bit 4 empties the queue before adding. Why: the original clears the deque first when bit 4 is set, then pushes.
#[test]
fn destinations_can_replace_the_queue() {
    let d = MySimDispatch::new(None);
    let mut a = Location::new();
    a.set_cell_position(1, 1);
    d.add_destination_location(&a, 0);
    d.add_destination_location(&a, 0);
    let mut b = Location::new();
    b.set_cell_position(9, 9);
    d.add_destination_location(&b, 4);
    let q = d.destinations.borrow();
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].cell_x, 9);
}

/// Behaviour: a model key stored for a type is replaced by the next store for the same type. Why: the original assigns through the map's index operator.
#[test]
fn a_model_key_is_replaced_by_the_next_store() {
    let d = MySimDispatch::new(None);
    assert!(d.set_model_base_res_key(1, &key(1, 2, 3), 7));
    assert!(d.set_model_base_res_key(1, &key(4, 5, 6), 8));
    let m = d.models.borrow();
    assert_eq!(m.len(), 1);
    assert_eq!(m[&1].1, 8);
    assert_eq!(m[&1].0.instance_id, 6);
}

/// Behaviour: changing the offset of a model type without an entry fails. Why: the original's map search finds nothing and returns 0.
#[test]
fn a_model_offset_needs_an_entry() {
    let d = MySimDispatch::new(None);
    assert!(!d.set_model_offset(1, 5, false));
}

/// Behaviour: changing the offset of a stored model type updates it and succeeds without an automaton. Why: the original writes the offset into the entry and returns 1 when no animation is applied.
#[test]
fn a_model_offset_updates_the_entry() {
    let d = MySimDispatch::new(None);
    d.set_model_base_res_key(2, &key(1, 2, 3), 0);
    assert!(d.set_model_offset(2, 12, false));
    assert_eq!(d.models.borrow()[&2].1, 12);
    assert!(d.set_model_offset(2, 13, true));
    assert_eq!(d.models.borrow()[&2].1, 13);
}

/// Behaviour: a travel type without a model gives its fixed automaton group and model type -1 for transit, and group 0 with model 16907 for walking. Why: the original switch gives 16896, 16917, 16919, 16940, 16942 for types 2, 3, 6, 7, 8 and 0 / 16907 for type 1.
#[test]
fn travel_types_map_to_their_groups() {
    let d = MySimDispatch::new(None);
    let want: [(i32, i32, i32); 6] =
        [(1, 0, 16907), (2, -1, 16896), (3, -1, 16917), (6, -1, 16919), (7, -1, 16940), (8, -1, 16942)];
    for (travel, model, group) in want {
        let (mut g, mut m) = (99, 99);
        d.get_auto_group_and_model_type(travel, Some(&mut g), Some(&mut m));
        assert_eq!((m, g), (model, group), "travel {travel}");
    }
}

/// Behaviour: travel types 4 and 5 and unknown ones give no group and no model. Why: the original returns model -1 and group 0 for types 4 and 5 and for anything above 8 but 254.
#[test]
fn unknown_travel_types_give_no_group() {
    let d = MySimDispatch::new(None);
    for travel in [4, 5, 9, 100, 253, 255] {
        let (mut g, mut m) = (99, 99);
        d.get_auto_group_and_model_type(travel, Some(&mut g), Some(&mut m));
        assert_eq!((m, g), (-1, 0), "travel {travel}");
    }
}

/// Behaviour: outputs left out are not written. Why: the original checks each output pointer for null before storing.
#[test]
fn missing_outputs_are_skipped() {
    let d = MySimDispatch::new(None);
    let mut g = 99;
    d.get_auto_group_and_model_type(2, Some(&mut g), None);
    assert_eq!(g, 16896);
    let mut m = 99;
    d.get_auto_group_and_model_type(2, None, Some(&mut m));
    assert_eq!(m, -1);
    d.get_auto_group_and_model_type(2, None, None);
}

/// Behaviour: a sim on foot or by car without a configured model uses the male or female pedestrian group. Why: the original returns 16714 minus the sim's male flag, model type 1 (2 for type 254 or when the first flag is set).
#[test]
fn a_walker_without_a_model_uses_the_gendered_group() {
    let sim = MySim::new(crate::my_sim::new_rz_timers());
    let d = MySimDispatch::new(Some(&sim));
    let (mut g, mut m) = (0, 0);
    d.get_auto_group_and_model_type(0, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (1, 16713));
    sim.is_male.set(false);
    d.get_auto_group_and_model_type(0, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (1, 16714));
    d.get_auto_group_and_model_type(254, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (2, 16714));
    d.set_flags(1, true);
    d.get_auto_group_and_model_type(0, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (2, 16714));
}

/// Behaviour: a walker with a non-empty model key uses the configured-model group. Why: the original returns 16647 when the stored key for the model type has any nonzero part, and falls back to the gendered group when the key is all zero.
#[test]
fn a_walker_with_a_model_key_uses_the_model_group() {
    let sim = MySim::new(crate::my_sim::new_rz_timers());
    let d = MySimDispatch::new(Some(&sim));
    d.set_model_base_res_key(1, &key(0, 0, 5), 0);
    let (mut g, mut m) = (0, 0);
    d.get_auto_group_and_model_type(0, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (1, 16647));
    d.set_model_base_res_key(1, &key(0, 0, 0), 0);
    d.get_auto_group_and_model_type(0, Some(&mut g), Some(&mut m));
    assert_eq!((m, g), (1, 16713));
}

/// Behaviour: the automata manager is chosen by group: vehicles for the transit and car groups, pedestrians for the three walker groups, none otherwise. Why: the original tests the group against a 47-bit mask starting at 16896 and then against 16647, 16713 and 16714.
#[test]
fn the_manager_is_chosen_by_group() {
    for g in [16896, 16907, 16917, 16919, 16940, 16942] {
        assert_eq!(pick_automata_manager_kind(g), 1, "group {g}");
    }
    for g in [16647, 16713, 16714] {
        assert_eq!(pick_automata_manager_kind(g), 2, "group {g}");
    }
    for g in [0, 16646, 16897, 16943, 17000, -1] {
        assert_eq!(pick_automata_manager_kind(g), 0, "group {g}");
    }
}

/// Behaviour: the transit wait is zeroed once 16 minutes have passed since it was recorded and the busy flag is clear. Why: the original zeroes the field when flag 0x10 is off and the clock minus the field is at least 16.
#[test]
fn the_transit_wait_expires_after_sixteen_minutes() {
    let d = MySimDispatch::new(None);
    d.put_transit_switch_wait(5);
    d.put_clock_counter(20);
    assert_eq!(d.get_transit_switch_wait_time_munutes(), 5);
    d.put_clock_counter(21);
    assert_eq!(d.get_transit_switch_wait_time_munutes(), 0);
    assert_eq!(d.transit_switch_wait(), 0);
}

/// Behaviour: with the busy flag set the transit wait never expires. Why: the original skips the zeroing when bit 0x10 is set.
#[test]
fn the_busy_flag_keeps_the_transit_wait() {
    let d = MySimDispatch::new(None);
    d.set_flags(0x10, true);
    d.put_transit_switch_wait(5);
    d.put_clock_counter(500);
    assert_eq!(d.get_transit_switch_wait_time_munutes(), 5);
}

/// Behaviour: a stuck sim on foot or by car that is idle gets the stuck-route flags plus the stuck marks. Why: the original sets 9217 (0x2401) when flags 0x12 and 1 are clear and the travel type is at most 1, then always sets 1088 (0x440).
#[test]
fn a_stuck_walker_gets_the_route_flags() {
    let d = MySimDispatch::new(None);
    d.put_travel_type(1);
    d.set_stuck();
    assert_eq!(d.flags.get(), 0x2401 | 0x440);
}

/// Behaviour: a stuck sim on another travel type only gets the stuck marks. Why: the original skips 9217 when the travel type is above 1 (255 included, as unsigned).
#[test]
fn a_stuck_transit_sim_only_gets_the_marks() {
    let d = MySimDispatch::new(None);
    d.put_travel_type(2);
    d.set_stuck();
    assert_eq!(d.flags.get(), 0x440);
    let e = MySimDispatch::new(None);
    e.put_travel_type(-1);
    e.set_stuck();
    assert_eq!(e.flags.get(), 0x440);
}

/// Behaviour: with flag 2 set the route flags are added whatever the travel type, unless flag 1 is set. Why: the original's second branch tests only the low flag bit.
#[test]
fn flag_two_sets_the_route_flags_for_any_travel_type() {
    let d = MySimDispatch::new(None);
    d.set_flags(0x02, true);
    d.put_travel_type(7);
    d.set_stuck();
    assert_eq!(d.flags.get(), 0x2401 | 0x440 | 0x02);
    let e = MySimDispatch::new(None);
    e.set_flags(0x13, true);
    e.set_stuck();
    assert_eq!(e.flags.get(), 0x13 | 0x440);
}

/// Behaviour: saving a dispatch and loading it into another one reproduces the same bytes. Why: the original Read consumes exactly the fields Write produces, in the same order, for the counters, the four locations, the name, the route, the model table and the destination queue.
#[test]
fn a_save_round_trip_reproduces_the_record() {
    let _w = World::builder().bus().build();
    let d = MySimDispatch::new(None);
    d.state.set(2);
    d.put_previous_state(1);
    d.flags.set(0x2441);
    d.put_travel_type(1);
    d.put_clock_counter(77);
    d.put_tracking_id(9);
    d.put_leg_end(1);
    d.put_route_index(1);
    *d.name.borrow_mut() = EngineString::from("Pat");
    d.current_location.borrow_mut().set_cell_position(4, 6);
    d.destination.borrow_mut().set_cell_position(8, 9);
    d.commute_destination.borrow_mut().set_by_commute();
    d.route.borrow_mut().push_back(PathFinder_RouteData::new(1, 2, 3));
    d.route.borrow_mut().push_back(PathFinder_RouteData::new(4, 5, 6));
    d.set_model_base_res_key(2, &key(10, 20, 30), 4);
    d.put_current_model_type(2);
    let mut dest = Location::new();
    dest.set_cell_position(1, 2);
    dest.dwell_time = 3;
    dest.deadline = 4;
    d.add_destination_location(&dest, 0);

    let first = RamSegment::new();
    assert!(first.write(&*d, CLSID_MY_SIM_DISPATCH, 0, 1));
    let back = MySimDispatch::new(None);
    assert!(first.read(&*back, CLSID_MY_SIM_DISPATCH, 0, 1));
    assert_eq!(back.loaded_from_save.get(), 1);
    assert_eq!((back.state.get(), back.previous_state(), back.flags.get()), (2, 1, 0x2441));
    assert_eq!(back.route.borrow().len(), 2);
    assert_eq!(back.models.borrow()[&2].0.instance_id, 30);
    assert_eq!(back.destinations.borrow()[0].dwell_time, 3);
    assert_eq!(back.current_location.borrow().cell_x, 4);
    assert_eq!(back.commute_destination.borrow().is_commute, 1);

    let second = RamSegment::new();
    assert!(second.write(&*back, CLSID_MY_SIM_DISPATCH, 0, 1));
    assert_eq!(first.record(CLSID_MY_SIM_DISPATCH, 0, 1), second.record(CLSID_MY_SIM_DISPATCH, 0, 1));
}
