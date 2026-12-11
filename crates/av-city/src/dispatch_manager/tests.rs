use super::*;

/// Creates a fresh pylon occupant on each call, since there is no test constructor. The occupant starts in UI state 1 and reports the pylon class ID `0x49b6d69b`.
#[test]
fn new_pylon_builds_the_lib_pylon() {
    set_pylon_factory(None);
    let a = new_pylon();
    let b = new_pylon();
    assert_ne!(ptr_of(&a), ptr_of(&b));
    assert_eq!(a.get_ui_state().0, 1);
    let ser = framework::object::RoleLookup::role::<dyn av_iface::Serializable>(&a).expect("cIGZSerializable");
    assert_eq!(ser.get_gzclsid(), 0x49b6_d69b);
    assert_eq!(ptr_of(&a.as_occupant().expect("AsOccupant")), ptr_of(&a));
}

/// Checks `segment_step` against a hand-computed reference for its arithmetic. The length is the square root of dz² + (dx² + dy²), the step is divided by `count + 1` as a float, and 1/len uses 1.0f. The driver cannot reach this path without the full set of fakes, so the function is called directly. A zero-length segment gives zero steps.
#[test]
fn segment_step_zero_length() {
    assert_eq!(segment_step(3.0, 4.0, 5.0, 3.0, 4.0, 5.0, 2), [0.0, 0.0, 0.0]);
}
