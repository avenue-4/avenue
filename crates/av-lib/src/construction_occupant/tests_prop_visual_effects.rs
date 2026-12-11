//! T11: the sparks and dust fields are the visual-effect interface of a single visual-effect object, so the pointers that Read obtains by querying that interface are non-null, and the daily simulation and sparks repositioning reach them as expected.
use super::*;
use framework::object::RoleLookup;

#[test]
fn read_qi_gives_the_effect_face() {
    // What ReadSerializable gets from the stream: the factory's object as Serializable.
    let v = VisualEffectObject::new();
    let ser: Rc<dyn Serializable> = v.clone();
    let face = ser.role::<dyn PropOccupantVisualEffectInterface>();
    let face = face.expect("QI 0x2977aa49 of a cSC4PropOccupantVisualEffect");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&face), Rc::as_ptr(&v)));
    // (The old assertion that a QI for the concrete struct came back null is gone: the typed
    // query only hands out `Rc<dyn I>`, the T11 null cannot be written.)
}
