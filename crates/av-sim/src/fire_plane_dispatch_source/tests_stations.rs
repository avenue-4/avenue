//! The station list: which occupants become stations, the vehicle index ranges they get, and the
//! station property reads.
use super::tests_support::*;
use super::*;
use av_testkit::{FakeOccupant, FakeValue};

/// Behaviour: a new source starts with no stations and the next free index at 1. Why: the original constructor empties the list and sets the highest-index field to 1.
#[test]
fn new_source_is_empty() {
    let s = Source::new();
    assert!(s.stations.borrow().is_empty());
    assert_eq!(s.next_dispatch_index.get(), 1);
    assert!(!s.initialized.get());
}

/// Behaviour: a building with vehicles becomes a station with all vehicles at home and index 1. Why: the original puts the building in the list, sets the mask to (1 << count) - 1 and, with the highest-index field below 2, gives first index 1.
#[test]
fn first_station_gets_index_one_and_all_vehicles_home() {
    let s = Source::new();
    let a = with_count(0, 0, 3);
    add(&s, &a);
    assert!(listed(&s, &a));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b111));
    assert_eq!(stored(&a, PROP_DISPATCH_FIRST_INDEX), Some(1));
    assert_eq!(s.next_dispatch_index.get(), 4);
}

/// Behaviour: an old mask is overwritten when the station is added. Why: the original always writes (1 << count) - 1, whatever the building carried.
#[test]
fn insert_resets_a_stale_mask() {
    let s = Source::new();
    let a = station(0, 0, 2, 0, 9);
    add(&s, &a);
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b11));
}

/// Behaviour: the second station takes the range after the first. Why: the original scans from index 1 and jumps past every used slot, and the first station used 1..=3.
#[test]
fn second_station_follows_the_first_range() {
    let s = Source::new();
    let a = with_count(0, 0, 3);
    let b = with_count(1, 0, 2);
    add(&s, &a);
    add(&s, &b);
    assert_eq!(stored(&b, PROP_DISPATCH_FIRST_INDEX), Some(4));
    assert_eq!(s.next_dispatch_index.get(), 6);
    assert_eq!(s.stations.borrow().len(), 2);
}

/// Behaviour: a freed range is reused by a station that fits. Why: the original takes the lowest start whose slots no other station uses, and removal does not shrink the highest-index field.
#[test]
fn freed_range_is_reused() {
    let s = Source::new();
    let a = with_count(0, 0, 2);
    let b = with_count(1, 0, 2);
    add(&s, &a);
    add(&s, &b);
    assert_eq!(stored(&b, PROP_DISPATCH_FIRST_INDEX), Some(3));
    s.do_occupant_removed(&a.occupant());
    let c = with_count(2, 0, 2);
    add(&s, &c);
    assert_eq!(stored(&c, PROP_DISPATCH_FIRST_INDEX), Some(1));
    assert_eq!(s.next_dispatch_index.get(), 5);
}

/// Behaviour: a station too big for the freed gap goes after the last used slot. Why: the scan restarts past each used slot and, once the next start reaches the highest-index field, takes it.
#[test]
fn too_small_gap_is_skipped() {
    let s = Source::new();
    let a = with_count(0, 0, 2);
    let b = with_count(1, 0, 1);
    add(&s, &a);
    add(&s, &b);
    assert_eq!(stored(&b, PROP_DISPATCH_FIRST_INDEX), Some(3));
    s.do_occupant_removed(&a.occupant());
    let c = with_count(2, 0, 3);
    add(&s, &c);
    assert_eq!(stored(&c, PROP_DISPATCH_FIRST_INDEX), Some(4));
    assert_eq!(s.next_dispatch_index.get(), 7);
}

/// Behaviour: the highest-index field only ever grows. Why: the original stores max(itself, first + count).
#[test]
fn next_index_never_shrinks() {
    let s = Source::new();
    s.next_dispatch_index.set(50);
    let a = with_count(0, 0, 2);
    add(&s, &a);
    assert_eq!(s.next_dispatch_index.get(), 50);
}

/// Behaviour: only buildings are stations. Why: the original returns early unless the occupant type is the building type.
#[test]
fn non_buildings_are_ignored() {
    let s = Source::new();
    let o = FakeOccupant::at_cell(0x1234, 0, 0).with(PROP_DISPATCH_COUNT, FakeValue::Uint32(3));
    add(&s, &o);
    assert!(s.stations.borrow().is_empty());
    assert_eq!(s.next_dispatch_index.get(), 1);
}

/// Behaviour: a building with zero vehicles is not a station. Why: the original returns when the count is not above zero.
#[test]
fn zero_count_is_not_a_station() {
    let s = Source::new();
    add(&s, &with_count(0, 0, 0));
    assert!(s.stations.borrow().is_empty());
}

/// Behaviour: a negative count is not a station. Why: the original reads the count as a signed integer and requires it to be above zero.
#[test]
fn negative_count_is_not_a_station() {
    let s = Source::new();
    let o = FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, 0, 0).with(PROP_DISPATCH_COUNT, FakeValue::Sint32(-1));
    add(&s, &o);
    assert!(s.stations.borrow().is_empty());
}

/// Behaviour: a building without the count property is not a station. Why: the original leaves the count at 0 when the property is missing and returns.
#[test]
fn missing_count_is_not_a_station() {
    let s = Source::new();
    add(&s, &bare(0, 0));
    assert!(s.stations.borrow().is_empty());
}

/// Behaviour: removing a station drops it from the list. Why: the original erases the first list entry that is that building.
#[test]
fn removal_drops_the_station() {
    let s = Source::new();
    let a = with_count(0, 0, 1);
    let b = with_count(1, 0, 1);
    add(&s, &a);
    add(&s, &b);
    s.do_occupant_removed(&a.occupant());
    assert!(!listed(&s, &a));
    assert!(listed(&s, &b));
}

/// Behaviour: removing something that is not a station changes nothing. Why: the original searches the list and returns when there is no match.
#[test]
fn removing_an_unknown_building_is_harmless() {
    let s = Source::new();
    let a = with_count(0, 0, 1);
    add(&s, &a);
    s.do_occupant_removed(&with_count(5, 5, 1).occupant());
    assert_eq!(s.stations.borrow().len(), 1);
}

/// Behaviour: a non-building removal is ignored even when the object is listed. Why: the original checks the occupant type before searching.
#[test]
fn removing_a_non_building_keeps_the_entry() {
    let s = Source::new();
    let o = FakeOccupant::at_cell(0x1234, 0, 0);
    push(&s, &o);
    s.do_occupant_removed(&o.occupant());
    assert_eq!(s.stations.borrow().len(), 1);
}

/// Behaviour: a station listed twice loses one entry per removal. Why: the original erases only the first match.
#[test]
fn removal_erases_only_the_first_match() {
    let s = Source::new();
    let a = with_count(0, 0, 1);
    push(&s, &a);
    push(&s, &a);
    s.do_occupant_removed(&a.occupant());
    assert_eq!(s.stations.borrow().len(), 1);
}

/// Behaviour: removal keeps the highest-index field. Why: the original never lowers it.
#[test]
fn removal_keeps_the_next_index() {
    let s = Source::new();
    let a = with_count(0, 0, 4);
    add(&s, &a);
    s.do_occupant_removed(&a.occupant());
    assert_eq!(s.next_dispatch_index.get(), 5);
}

/// Behaviour: the station list is handed out as a copy and says whether it has any. Why: the original clears the output, appends every station and answers whether the count is non-zero.
#[test]
fn get_stations_copies_the_list() {
    let s = Source::new();
    let a = with_count(0, 0, 1);
    let b = with_count(1, 0, 1);
    push(&s, &a);
    push(&s, &b);
    let stale = with_count(9, 9, 1).occupant();
    let mut out = vec![stale];
    assert!(s.get_stations(&mut out));
    assert_eq!(out.len(), 2);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&out[0]), Rc::as_ptr(&a)));
    assert!(std::ptr::addr_eq(Rc::as_ptr(&out[1]), Rc::as_ptr(&b)));
}

/// Behaviour: with no stations the copy is empty and the answer is false. Why: the original returns whether the copied count is non-zero, after clearing the output.
#[test]
fn get_stations_of_an_empty_source_is_false() {
    let s = Source::new();
    let mut out = vec![with_count(9, 9, 1).occupant()];
    assert!(!s.get_stations(&mut out));
    assert!(out.is_empty());
}

/// Behaviour: the maximum dispatch count is the sum of the station counts. Why: the original adds each station's count property.
#[test]
fn max_dispatch_count_sums_the_stations() {
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    push(&s, &with_count(1, 0, 2));
    assert_eq!(s.get_max_possible_dispatch_count(), 5);
}

/// Behaviour: no stations means a maximum of zero. Why: the original returns 0 for an empty list.
#[test]
fn max_dispatch_count_of_no_stations_is_zero() {
    assert_eq!(Source::new().get_max_possible_dispatch_count(), 0);
}

/// Behaviour: a station without a count repeats the previous station's count. Why: the original declares the count variable once outside the loop, so a failed read leaves the last value to be added again.
#[test]
fn max_dispatch_count_repeats_the_last_count_for_a_station_without_one() {
    let s = Source::new();
    push(&s, &with_count(0, 0, 3));
    push(&s, &bare(1, 0));
    assert_eq!(s.get_max_possible_dispatch_count(), 6);
}

/// Behaviour: the available mask is cut to the vehicle count. Why: the original ANDs the stored mask with (1 << count) - 1.
#[test]
fn station_mask_is_clamped_to_the_count() {
    let s = Source::new();
    let a = station(0, 0, 3, 0xff, 7);
    let (mut mask, mut first, mut count) = (0u32, 0u32, 0u32);
    let ok = s.get_dispatches_at_station(Some(&a.occupant()), Some(&mut mask), Some(&mut first), Some(&mut count));
    assert!(ok);
    assert_eq!((mask, first, count), (0b111, 7, 3));
}

/// Behaviour: asking only for the count needs only the count property. Why: the original reads the mask and the first index only when the caller passes those outputs.
#[test]
fn count_alone_needs_only_the_count_property() {
    let s = Source::new();
    let a = with_count(0, 0, 4);
    let mut count = 0u32;
    assert!(s.get_dispatches_at_station(Some(&a.occupant()), None, None, Some(&mut count)));
    assert_eq!(count, 4);
}

/// Behaviour: a missing count property fails the read and writes nothing. Why: the original returns false straight after the failed count read.
#[test]
fn missing_count_fails_the_read() {
    let s = Source::new();
    let mut count = 77u32;
    assert!(!s.get_dispatches_at_station(Some(&bare(0, 0).occupant()), None, None, Some(&mut count)));
    assert_eq!(count, 77);
}

/// Behaviour: a missing mask fails the read but the count was already written. Why: the original stores the count before it reads the mask.
#[test]
fn missing_mask_fails_after_the_count_is_written() {
    let s = Source::new();
    let a = with_count(0, 0, 4);
    let (mut mask, mut count) = (5u32, 0u32);
    assert!(!s.get_dispatches_at_station(Some(&a.occupant()), Some(&mut mask), None, Some(&mut count)));
    assert_eq!((mask, count), (5, 4));
}

/// Behaviour: a missing first index fails the read when it is asked for. Why: the original reads it last and returns false when absent.
#[test]
fn missing_first_index_fails_the_read() {
    let s = Source::new();
    let a = FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, 0, 0)
        .with(PROP_DISPATCH_COUNT, FakeValue::Uint32(2))
        .with(PROP_DISPATCH_AVAILABLE_MASK, FakeValue::Uint32(3));
    let mut first = 5u32;
    assert!(!s.get_dispatches_at_station(Some(&a.occupant()), None, Some(&mut first), None));
    assert_eq!(first, 5);
}
