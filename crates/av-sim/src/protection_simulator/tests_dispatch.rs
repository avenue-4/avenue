//! Dispatches taken from and returned to stations, and the plain arithmetic of the base class.
use super::tests_support::*;
use super::*;
use std::cell::Cell;

/// Behaviour: asking for call 0 takes the first available dispatch and reports its call number. Why: the original scans the availability mask from bit 0 and returns the base number plus the bit's index.
#[test]
fn call_zero_takes_the_first_free_dispatch() {
    let h = host();
    let o = h.station(0b0110, 10, 3);
    let mut call = 0;
    assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert_eq!(call, 11);
    assert_eq!(h.mask_of(&o), 0b0100);
}

/// Behaviour: asking for a given call number takes exactly that dispatch. Why: the index is the call number minus the base, and its bit is cleared.
#[test]
fn explicit_call_takes_that_dispatch() {
    let h = host();
    let o = h.station(0b0111, 10, 3);
    let mut call = 12;
    assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert_eq!(call, 12);
    assert_eq!(h.mask_of(&o), 0b0011);
}

/// Behaviour: a call number beyond the station's dispatches is refused and nothing changes. Why: the original returns false when the index is above the count.
#[test]
fn call_beyond_the_count_is_refused() {
    let h = host();
    let o = h.station(0b0111, 10, 3);
    let mut call = 14;
    assert!(!h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert_eq!(call, 14);
    assert!(h.flags_log.borrow().is_empty());
}

/// Behaviour: a call number below the station's base is refused. Why: the index wraps to a huge unsigned value, which is above the count.
#[test]
fn call_below_the_base_is_refused() {
    let h = host();
    let o = h.station(0b0111, 10, 3);
    let mut call = 9;
    assert!(!h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert!(h.flags_log.borrow().is_empty());
}

/// Behaviour: with every dispatch out, asking for call 0 still answers true and leaves the mask empty. Why: the scan runs off the end and the original does not test for it; the call number is the base plus the count.
#[test]
fn call_zero_with_no_free_dispatch_leaves_mask_empty() {
    let h = host();
    let o = h.station(0, 10, 3);
    let mut call = 0;
    assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert_eq!(h.mask_of(&o), 0);
    assert_eq!(call, 13);
}

/// Behaviour: taking an explicit dispatch that is already out does not refuse it. Why: the original only clears the bit and never checks that it was set.
#[test]
fn explicit_call_already_out_is_accepted() {
    let h = host();
    let o = h.station(0b0001, 10, 3);
    let mut call = 11;
    assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert_eq!(h.mask_of(&o), 0b0001);
}

/// Behaviour: successive dispatches use the free bits in order. Why: each call clears the lowest set bit it finds.
#[test]
fn successive_dispatches_use_bits_in_order() {
    let h = host();
    let o = h.station(0b0111, 1, 3);
    let mut calls = Vec::new();
    for _ in 0..3 {
        let mut call = 0;
        assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
        calls.push(call);
    }
    assert_eq!(calls, vec![1, 2, 3]);
    assert_eq!(h.mask_of(&o), 0);
}

/// Behaviour: a returned dispatch sets its bit again. Why: the bit of the call number minus the base is added to the mask.
#[test]
fn return_sets_the_bit_again() {
    let h = host();
    let o = h.station(0b0101, 10, 3);
    assert!(h.base.return_dispatch_to_station(&h, Some(&o), 11));
    assert_eq!(h.mask_of(&o), 0b0111);
}

/// Behaviour: nothing can be returned to a station whose dispatches are all home. Why: the original refuses when the number of available bits reaches the station's count.
#[test]
fn return_to_a_full_station_is_refused() {
    let h = host();
    let o = h.station(0b0111, 10, 3);
    assert!(!h.base.return_dispatch_to_station(&h, Some(&o), 11));
    assert!(h.flags_log.borrow().is_empty());
}

/// Behaviour: a dispatch whose bit is already available is not returned twice. Why: the original refuses when the bit is already set.
#[test]
fn return_of_an_available_dispatch_is_refused() {
    let h = host();
    let o = h.station(0b0101, 10, 3);
    assert!(!h.base.return_dispatch_to_station(&h, Some(&o), 10));
    assert!(h.flags_log.borrow().is_empty());
}

/// Behaviour: revoking a dispatch is the same as returning it. Why: the original's revoke only calls the return routine.
#[test]
fn revoke_is_a_return() {
    let h = host();
    let o = h.station(0b0001, 10, 3);
    assert!(h.base.revoke_dispatch_from_station(&h, Some(&o), 12));
    assert_eq!(h.mask_of(&o), 0b0101);
}

/// Behaviour: taking a dispatch and returning it restores the mask. Why: the two operations clear and set the same bit.
#[test]
fn dispatch_then_return_restores_the_mask() {
    let h = host();
    let o = h.station(0b0111, 5, 3);
    let mut call = 0;
    assert!(h.base.dispatch_from_station(&h, &o, Some(&mut call)));
    assert!(h.base.return_dispatch_to_station(&h, Some(&o), call));
    assert_eq!(h.mask_of(&o), 0b0111);
}

/// Behaviour: the maximum dispatch count is the sum over all stations. Why: the original asks each station for its count and adds them up.
#[test]
fn max_dispatch_count_sums_the_stations() {
    let h = host();
    for c in [3, 2, 4] {
        let o = h.station(0, 1, c);
        h.base.stations.borrow_mut().push(Some(o));
    }
    assert_eq!(h.base.get_max_possible_dispatch_count(&h), 9);
}

/// Behaviour: with no stations the maximum is 0. Why: the original returns 0 for an empty list.
#[test]
fn max_dispatch_count_without_stations_is_zero() {
    let h = host();
    assert_eq!(h.base.get_max_possible_dispatch_count(&h), 0);
}

/// Behaviour: copying an occupant list replaces the destination and returns how many entries it got. Why: the original clears the destination, then appends and counts every entry.
#[test]
fn copy_occupant_list_replaces_and_counts() {
    let a = occ();
    let b = occ();
    let src = vec![Some(a.clone()), Some(b.clone())];
    let mut dst = vec![Some(occ())];
    assert_eq!(ProtectionSimulator::copy_occupant_list(&mut dst, &src), 2);
    assert_eq!(dst.len(), 2);
    assert!(same_occ(dst[0].as_ref(), &a));
    assert!(same_occ(dst[1].as_ref(), &b));
}

/// Behaviour: copying an empty list clears the destination and returns 0. Why: the destination is cleared first and nothing is appended.
#[test]
fn copy_empty_list_clears_the_destination() {
    let mut dst = vec![Some(occ())];
    assert_eq!(ProtectionSimulator::copy_occupant_list(&mut dst, &[]), 0);
    assert!(dst.is_empty());
}

/// Behaviour: the station query is true only when there is a station. Why: the original returns whether the copy count is non-zero.
#[test]
fn get_stations_is_true_only_with_stations() {
    let h = host();
    let mut out = Vec::new();
    assert!(!h.base.get_stations(&mut out));
    h.base.stations.borrow_mut().push(Some(occ()));
    assert!(h.base.get_stations(&mut out));
    assert_eq!(out.len(), 1);
}

/// Behaviour: scaling an effect multiplies the radius and truncates the two integer fields toward zero. Why: the original multiplies each as a float and stores the converted integer.
#[test]
fn adjust_effect_truncates_integer_fields() {
    let h = host();
    let mut ef = ProtectionEffect { x: 1.0, z: 2.0, radius: 100.0, value_c: 10, value_10: -10 };
    h.base.adjust_protection_effect(&mut ef, 0.25);
    assert_eq!(ef, ProtectionEffect { x: 1.0, z: 2.0, radius: 25.0, value_c: 2, value_10: -2 });
}

/// Behaviour: scaling by 0 clears the radius and both values but keeps the position. Why: only the three scaled fields are touched.
#[test]
fn adjust_effect_by_zero_keeps_the_position() {
    let h = host();
    let mut ef = ProtectionEffect { x: 5.0, z: 6.0, radius: 100.0, value_c: 10, value_10: 20 };
    h.base.adjust_protection_effect(&mut ef, 0.0);
    assert_eq!(ef, ProtectionEffect { x: 5.0, z: 6.0, radius: 0.0, value_c: 0, value_10: 0 });
}

/// Behaviour: a cell value is scaled and rounded to the nearest whole number, halves to even. Why: the original adds a magic constant and reads the low bits.
#[test]
fn adjust_cell_rounds_halves_to_even() {
    assert_eq!(adjust_cell(100, 0.5), 50);
    assert_eq!(adjust_cell(3, 0.5), 2);
    assert_eq!(adjust_cell(5, 0.5), 2);
}

/// Behaviour: a cell value of 255 is kept and anything above is capped at 255. Why: the original caps results above 255 and floors negatives at 0.
#[test]
fn adjust_cell_caps_at_255_and_floors_at_zero() {
    assert_eq!(adjust_cell(255, 1.0), 255);
    assert_eq!(adjust_cell(256, 1.0), 255);
    assert_eq!(adjust_cell(i16::MAX, 1.0), 255);
    assert_eq!(adjust_cell(-1, 1.0), 0);
    assert_eq!(adjust_cell(i16::MIN, 1.0), 0);
}

/// Behaviour: a tract counts as zoned when any of its cells has a zone. Why: the original scans the square of cells under the tract.
#[test]
fn tract_is_zoned_when_any_cell_is() {
    let h = host();
    h.base.put_tract_size(2);
    let zone: Vec<Vec<Cell<i8>>> = (0..8).map(|_| (0..8).map(|_| Cell::new(0)).collect()).collect();
    zone[5][3].set(1);
    assert!(h.base.is_protection_grid_cell_zoned(2, 1, &zone));
    assert!(!h.base.is_protection_grid_cell_zoned(2, 2, &zone));
    assert!(!h.base.is_protection_grid_cell_zoned(1, 1, &zone));
    assert!(!h.base.is_protection_grid_cell_zoned(3, 1, &zone));
}

/// Behaviour: any non-zero zone value counts, including negative ones. Why: the original tests the zone byte against zero.
#[test]
fn negative_zone_value_counts_as_zoned() {
    let h = host();
    h.base.put_tract_size(1);
    let zone: Vec<Vec<Cell<i8>>> = (0..4).map(|_| (0..4).map(|_| Cell::new(0)).collect()).collect();
    zone[1][2].set(-3);
    assert!(h.base.is_protection_grid_cell_zoned(1, 2, &zone));
}
