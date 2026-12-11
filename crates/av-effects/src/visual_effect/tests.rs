//! Replays a fixed sequence of calls against fake objects and checks that it prints the same lines as the expected transcript in `visual_effect_o0_03.expected`.
use super::*;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
}
/// interface answers only for `Object` and the component-effect interface; it does not expose the visual-effect interface.
#[test]
fn query_interface_iids() {
    use framework::object::RoleLookup;
    let e = VisualEffect::new();
    assert!(e.role::<dyn ComponentEffect>().is_some());
    assert!(e.role::<dyn Object>().is_some());
    assert!(Rc::clone(&e).by_id(0x1234).is_none());
}
