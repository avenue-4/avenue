//! The trip reset of `LotImpl::UpdateTrafficVolume` (a lot that is not livable or has no travel
//! population): when it keeps the lot's trips and what single trip it leaves otherwise. Expected
//! values read off the original's function.
use super::*;

/// A trip of purpose `kind` with `flags`.
fn trip(kind: u8, flags: u8) -> Rc<TripData> {
    Rc::new(TripData { value_30: 9, byte_34: kind, byte_36: flags, byte_37: 3, float_3c: 7.0, ..TripData::default() })
}

/// The one trip a reset leaves for purpose `kind`.
fn reset_trip(kind: u8) -> TripData {
    TripData { value_30: 1, byte_34: kind, byte_35: 0, byte_36: 2, byte_37: 0, float_3c: 0.0, ..TripData::default() }
}

/// Behaviour: a lot with no trips, or whose first trip lacks flag 2, ends with exactly one trip:
/// count 1, the given purpose, wealth 0, flags 2, state 0, length 0.
/// Why: `UpdateTrafficVolume` clears the list and pushes that trip (bytes 0x35/0x36 written as the
/// u16 512) unless the list's first trip has flag bit 1.
#[test]
fn a_reset_leaves_one_flagged_trip() {
    let lot = LotImpl::new_default();
    lot.reset_trips(3);
    assert_eq!(lot.trip_data.borrow().iter().map(|t| (**t).clone()).collect::<Vec<_>>(), [reset_trip(3)]);
    let lot = LotImpl::new_default();
    *lot.trip_data.borrow_mut() = vec![trip(0, 0), trip(1, 2)];
    lot.reset_trips(0);
    assert_eq!(lot.trip_data.borrow().iter().map(|t| (**t).clone()).collect::<Vec<_>>(), [reset_trip(0)]);
}

/// Behaviour: when the first trip has flag 2 (a lot already reset), the trips are kept as they are,
/// whatever purpose is asked.
/// Why: `UpdateTrafficVolume` returns before the reset when the list is not empty and its first
/// trip has flag bit 1.
#[test]
fn a_reset_lot_keeps_its_trips() {
    let lot = LotImpl::new_default();
    let kept = vec![trip(0, 2), trip(1, 0)];
    *lot.trip_data.borrow_mut() = kept.clone();
    lot.reset_trips(3);
    assert_eq!(*lot.trip_data.borrow(), kept);
}
