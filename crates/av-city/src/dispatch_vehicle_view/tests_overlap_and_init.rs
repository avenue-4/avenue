use super::*;
use framework::object::RoleLookup;

/// Interface ID `0x452294aa` resolves to the sub-object held in the view's inner handle.
/// Any other ID is delegated to the base unknown-interface query, which answers interface ID `1` with `this`.
/// Returning None for ID `1` is incorrect.
#[test]
fn query_interface_answers_cigzunknown() {
    let v = DispatchVehicleView::new().into_rc();
    assert!(v.role::<dyn Object>().is_some());
    // Without `into_rc` there is no owning Rc to hand out.
    let bare = Rc::new(DispatchVehicleView::new());
    assert!(bare.role::<dyn Object>().is_none());
}
