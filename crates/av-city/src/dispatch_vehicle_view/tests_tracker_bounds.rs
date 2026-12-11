use super::*;

/// Behaviour: a tracker type outside the seven known ones is ignored when setting the maximum.
/// Why: the type comes from callers outside the view, and indexing past the table would panic.
#[test]
fn set_indicator_max_ignores_out_of_range_tracker() {
    let v = DispatchVehicleView::new();
    v.set_indicator_max(7, 5);
    v.set_indicator_max(u32::MAX, 5);
    assert_eq!(*v.indicator_max.borrow(), [0; 7]);
    v.set_indicator_max(6, 5);
    assert_eq!(v.indicator_max.borrow()[6], 5);
}
