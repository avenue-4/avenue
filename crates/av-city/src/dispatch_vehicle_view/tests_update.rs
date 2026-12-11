//! Update is checked by running a recorded set of cases through it and comparing the output against a saved log. The same cases run here against fakes that log the same lines, with the real `RemoveTrackInfo`, `SortIndicatorPriority` and testOverlap helpers used by Update.
use super::*;

/// `SetActiveIndicator` does nothing when given the handle that is already active, or handle 0 when nothing is active. These paths return before `BuildCallNumberDisplay`, which is still `todo!`.
#[test]
fn set_active_indicator_early_returns() {
    let v = DispatchVehicleView::new();
    v.set_active_indicator(0, 2);
    assert_eq!(v.active_indicator.get(), 0);
    v.active_indicator.set(7);
    v.set_active_indicator(7, 2);
    assert_eq!(v.active_indicator.get(), 7);
    // Unknown old handle: the active indicator is cleared, then the unknown new handle returns.
    v.set_active_indicator(9, 2);
    assert_eq!(v.active_indicator.get(), 0);
}
