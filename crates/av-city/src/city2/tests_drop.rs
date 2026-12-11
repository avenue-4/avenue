use super::*;

/// Behaviour: dropping an initialized city that was never shut down completes without panicking and frees the city (no reference is left behind).
/// Why: the last `Rc` is gone while `Drop` runs, so the city cannot be turned back into a message target there.
#[test]
fn drop_without_shutdown_does_not_panic() {
    let city = City::new_with(1, 1, 1);
    city.st.borrow_mut().initialized = 1;
    // Creating the city published it in the global city slot, which holds a second strong reference
    // until the app empties it on release. Empty it so that `drop` below really runs `Drop`.
    ::av_lib::sl_accessor::on_city_create(None);
    let weak = Rc::downgrade(&city);
    assert_eq!(Rc::strong_count(&city), 1, "the test must hold the only strong reference");
    drop(city);
    assert!(weak.upgrade().is_none(), "dropping the last reference frees the city");
}
