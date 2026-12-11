//! Taking vehicles out of stations and putting them back: the mask bookkeeping and the nearest
//! station choice.
use super::tests_support::*;
use super::*;
use av_testkit::World;

/// Behaviour: the source handles only its own dispatch type. Why: the original compares the argument with the type set by the constructor.
#[test]
fn handles_only_its_own_dispatch_type() {
    let s = Source::new();
    assert!(s.can_handle_dispatch_type(DISPATCH_TYPE));
    assert!(!s.can_handle_dispatch_type(DISPATCH_TYPE + 1));
    assert!(!s.can_handle_dispatch_type(0));
}

/// Behaviour: the lowest vehicle at home leaves first and its index is first + bit. Why: the original scans bits from 0 for the first set one, clears it and reports first index + bit number.
#[test]
fn dispatch_takes_the_lowest_vehicle_at_home() {
    let s = Source::new();
    let a = station(0, 0, 4, 0b1010, 10);
    let mut index = 0u32;
    assert!(s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(index, 11);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b1000));
}

/// Behaviour: with no vehicle at home the index is first + count and the mask is unchanged. Why: the original loop runs to the count without finding a set bit and still reports success.
#[test]
fn dispatch_from_an_empty_station_reports_the_count_slot() {
    let s = Source::new();
    let a = station(0, 0, 3, 0, 10);
    let mut index = 0u32;
    assert!(s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(index, 13);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0));
}

/// Behaviour: a requested index clears that vehicle's bit. Why: the original subtracts the first index from the requested one and clears that bit.
#[test]
fn dispatch_of_a_requested_index_clears_its_bit() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 20);
    let mut index = 22u32;
    assert!(s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(index, 22);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b011));
}

/// Behaviour: a requested index past the station's range is refused and the mask stays. Why: the original returns false when the offset is above the count.
#[test]
fn dispatch_of_an_index_past_the_range_fails() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 20);
    let mut index = 24u32;
    assert!(!s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(index, 24);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
}

/// Behaviour: an index below the station's first index is refused. Why: the offset is computed unsigned, so it wraps above the count and the original returns false.
#[test]
fn dispatch_of_an_index_below_the_range_fails() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 20);
    let mut index = 19u32;
    assert!(!s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
}

/// Behaviour: the offset equal to the count passes the range check. Why: the original refuses only offsets strictly above the count.
#[test]
fn dispatch_of_the_count_offset_is_accepted() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 20);
    let mut index = 23u32;
    assert!(s.dispatch_from_station(Some(&a.occupant()), &mut index));
    assert_eq!(index, 23);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
}

/// Behaviour: a vehicle comes home by setting its bit again. Why: the original ORs 1 << (index - first) into the mask while fewer than count bits are set.
#[test]
fn returning_a_vehicle_sets_its_bit() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b101, 5);
    assert!(s.return_dispatch_to_station(Some(&a.occupant()), 6));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
}

/// Behaviour: nothing is returned to a station whose vehicles are all home. Why: the original counts the set bits and returns false when they reach the count.
#[test]
fn returning_to_a_full_station_fails() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 5);
    assert!(!s.return_dispatch_to_station(Some(&a.occupant()), 6));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
}

/// Behaviour: stray high bits do not count as vehicles at home. Why: the mask is read already clamped to the count, so only the bits below the count are counted.
#[test]
fn stray_mask_bits_are_not_counted_when_returning() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b1111_1001, 5);
    assert!(s.return_dispatch_to_station(Some(&a.occupant()), 6));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b011));
}

/// Behaviour: returning a vehicle that is already home fails. Why: the original refuses when the bit is already set.
#[test]
fn returning_a_vehicle_twice_fails() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b001, 5);
    assert!(!s.return_dispatch_to_station(Some(&a.occupant()), 5));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b001));
}

/// Behaviour: revoking a dispatch returns the vehicle the same way. Why: the original's revoke simply calls the return routine.
#[test]
fn revoke_returns_the_vehicle() {
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 1);
    assert!(s.revoke_dispatch_from_station(Some(&a.occupant()), 2));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b11));
    assert!(!s.revoke_dispatch_from_station(Some(&a.occupant()), 2));
}

/// Behaviour: the station nearest to the target sends a vehicle. Why: the original measures the 2D distance from each station with a vehicle at home and keeps the smallest.
#[test]
fn nearest_station_with_a_vehicle_wins() {
    let s = Source::new();
    let a = station(0, 0, 2, 0b11, 1);
    let b = station(10, 0, 3, 0b110, 20);
    let c = station(5, 5, 2, 0b11, 40);
    push(&s, &a);
    push(&s, &b);
    push(&s, &c);
    let mut index = 99u32;
    let got = s.dispatch_from_nearest_station(100.0, 90.0, &mut index).expect("a station");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&c)));
    assert_eq!(index, 40);
    assert_eq!(stored(&c, PROP_DISPATCH_AVAILABLE_MASK), Some(0b10));
}

/// Behaviour: a station with no vehicle at home is skipped even when it is nearest. Why: the original only measures stations whose mask is not zero.
#[test]
fn nearest_station_skips_an_empty_one() {
    let s = Source::new();
    let a = station(0, 0, 2, 0b11, 1);
    let b = station(10, 0, 3, 0b110, 20);
    let c = station(5, 5, 2, 0, 40);
    push(&s, &a);
    push(&s, &b);
    push(&s, &c);
    let mut index = 0u32;
    let got = s.dispatch_from_nearest_station(100.0, 90.0, &mut index).expect("a station");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&b)));
    assert_eq!(index, 21);
    assert_eq!(stored(&b, PROP_DISPATCH_AVAILABLE_MASK), Some(0b100));
}

/// Behaviour: the index passed in is ignored by the nearest-station dispatch. Why: the original sets it to 0 before dispatching so the lowest vehicle at home goes.
#[test]
fn nearest_station_ignores_the_incoming_index() {
    let s = Source::new();
    let a = station(0, 0, 3, 0b111, 7);
    push(&s, &a);
    let mut index = 9u32;
    assert!(s.dispatch_from_nearest_station(0.0, 0.0, &mut index).is_some());
    assert_eq!(index, 7);
}

/// Behaviour: with equal distances the station listed first sends the vehicle. Why: the original replaces the best station only when the new distance is strictly smaller.
#[test]
fn nearest_station_tie_goes_to_the_first() {
    let s = Source::new();
    let a = station(3, 3, 1, 1, 1);
    let b = station(3, 3, 1, 1, 2);
    push(&s, &a);
    push(&s, &b);
    let mut index = 0u32;
    let got = s.dispatch_from_nearest_station(50.0, 50.0, &mut index).expect("a station");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&a)));
    assert_eq!(index, 1);
    assert_eq!(stored(&b, PROP_DISPATCH_AVAILABLE_MASK), Some(1));
}

/// Behaviour: with no stations nothing is dispatched and the index is 0. Why: the original sets the index to 0 and returns no station for an empty list.
#[test]
fn nearest_station_of_an_empty_source_is_none() {
    let s = Source::new();
    let mut index = 5u32;
    assert!(s.dispatch_from_nearest_station(0.0, 0.0, &mut index).is_none());
    assert_eq!(index, 0);
}

/// Behaviour: when every station is empty nothing is dispatched. Why: no station passes the vehicle-at-home test, so the original returns no station with the index 0.
#[test]
fn nearest_station_with_every_station_empty_is_none() {
    let s = Source::new();
    push(&s, &station(0, 0, 2, 0, 1));
    let mut index = 5u32;
    assert!(s.dispatch_from_nearest_station(0.0, 0.0, &mut index).is_none());
    assert_eq!(index, 0);
}

/// Behaviour: nothing can be dispatched without stations. Why: the original returns false when the maximum possible count is not above zero, and leaves the flag alone.
#[test]
fn can_dispatch_needs_stations() {
    let r = rig();
    let s = Source::new();
    let mut at_max = true;
    assert!(!s.can_dispatch(0.0, 0.0, &mut at_max));
    assert!(at_max);
    assert!(r.dm.counted.borrow().is_empty());
}

/// Behaviour: below the number of vehicles the source is not at its maximum. Why: the original reports whether the dispatch count of its type has reached the sum of the station counts.
#[test]
fn can_dispatch_below_the_maximum() {
    let r = rig();
    r.dm.counts.borrow_mut().insert(DISPATCH_TYPE, 2);
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    let mut at_max = true;
    assert!(s.can_dispatch(0.0, 0.0, &mut at_max));
    assert!(!at_max);
    assert_eq!(*r.dm.counted.borrow(), vec![DISPATCH_TYPE]);
}

/// Behaviour: at the number of vehicles the source is at its maximum. Why: the original compares with greater-or-equal.
#[test]
fn can_dispatch_at_the_maximum() {
    let r = rig();
    r.dm.counts.borrow_mut().insert(DISPATCH_TYPE, 3);
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    let mut at_max = false;
    assert!(s.can_dispatch(0.0, 0.0, &mut at_max));
    assert!(at_max);
}

/// Behaviour: a negative dispatch count reads as a huge number and counts as at the maximum. Why: the original compares the dispatch count as unsigned.
#[test]
fn can_dispatch_compares_unsigned() {
    let r = rig();
    r.dm.counts.borrow_mut().insert(DISPATCH_TYPE, -1);
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    let mut at_max = false;
    assert!(s.can_dispatch(0.0, 0.0, &mut at_max));
    assert!(at_max);
}

/// Behaviour: without a dispatch manager nothing can be dispatched. Why: the original returns false when the dispatch manager service is null.
#[test]
fn can_dispatch_needs_a_dispatch_manager() {
    let _w = World::builder().build();
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    let mut at_max = true;
    assert!(!s.can_dispatch(0.0, 0.0, &mut at_max));
    assert!(at_max);
}

/// Behaviour: a finished dispatch sends its vehicle back to the station the manager names. Why: the original reads the dispatch info and returns the vehicle with the info's index to the info's station.
#[test]
fn dispatch_end_returns_the_vehicle() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    r.dm.infos.borrow_mut().insert(7, (Some(a.occupant()), 6));
    s.do_dispatch_end(7);
    assert_eq!(*r.dm.asked.borrow(), vec![7]);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b11));
}

/// Behaviour: an unknown dispatch id changes nothing. Why: the original returns when the dispatch info lookup fails.
#[test]
fn dispatch_end_of_an_unknown_dispatch_does_nothing() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    s.do_dispatch_end(8);
    assert_eq!(*r.dm.asked.borrow(), vec![8]);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b01));
}

/// Behaviour: ending a dispatch without a dispatch manager is harmless. Why: the original returns when the dispatch manager service is null.
#[test]
fn dispatch_end_without_a_manager_does_nothing() {
    // The city knows a dispatch for a station, but the dispatch manager service is not registered.
    let dm = Rc::new(Dm::default());
    let om = Rc::new(Om::default());
    let _w = World::builder().city(Rc::new(City { dm: dm.clone(), om })).build();
    let a = station(0, 0, 2, 0b01, 5);
    dm.infos.borrow_mut().insert(1, (Some(a.occupant()), 6));
    Source::new().do_dispatch_end(1);
    assert!(dm.asked.borrow().is_empty());
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b01));
}

/// Behaviour: a dispatch starting does nothing. Why: the original's begin handler is empty.
#[test]
fn dispatch_begin_does_nothing() {
    let r = rig();
    Source::new().do_dispatch_begin(3);
    assert!(r.dm.asked.borrow().is_empty());
}

/// Behaviour: an activated or deactivated dispatch only looks up its info. Why: the original asks the dispatch manager for the info and ignores the result.
#[test]
fn dispatch_activation_only_looks_up_the_info() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    r.dm.infos.borrow_mut().insert(4, (Some(a.occupant()), 6));
    s.do_dispatch_activated(4, true);
    s.do_dispatch_activated(4, false);
    assert_eq!(*r.dm.asked.borrow(), vec![4, 4]);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b01));
}
