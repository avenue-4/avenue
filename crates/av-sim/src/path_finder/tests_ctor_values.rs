//! Runs a fixed sequence of steps on a real object and prints the same lines a reference run would, so the results can be compared.
use super::*;

/// Expected fresh state after construction: weight 1.0, one internal flag field is 131074, another internal field is 3, and the queue is resized to 100.
#[test]
fn constructor_values() {
    let pf = PathFinder::new();
    let s = pf.s.borrow();
    assert_eq!(s.heuristic_weight.to_bits(), 1065353216);
    assert_eq!(u32::from(s.travel_types) | u32::from(s.travel_types_2) << 16, 131074);
    assert_eq!(s.trip_destination_filter.0, 3);
    assert_eq!((s.queue.heap.len(), s.queue.capacity), (100, 99));
}
