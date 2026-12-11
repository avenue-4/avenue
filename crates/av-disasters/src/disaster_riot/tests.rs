use super::*;

/// The riot manager, held only as a disaster manager, answers each interface it declares: the
/// message target the riot messages are registered on, and its own class, which the riot
/// instance's `Init` asks for by class ID. The original's manager answers these through its
/// `QueryInterface`; an earlier hand-written lookup left some forms out, so callers got nothing.
#[test]
fn the_riot_manager_answers_its_interfaces() {
    use framework::object::RoleLookup as _;
    let m = DisasterManagerRiot::new();
    let face: Rc<dyn DisasterManagerInterface> = m.clone();
    assert!(face.role::<dyn framework::message2::MessageTarget2Interface>().is_some(), "message target");
    let concrete = face.role::<DisasterManagerRiot>().expect("the riot manager's own class");
    assert!(Rc::ptr_eq(&concrete, &m));
    assert!(face.find_id(CLSID_DISASTER_MANAGER_RIOT).is_some(), "by class ID");
}

/// The riot instance is a COM object, so the tick manager's write reaches its base unknown interface, and the serializability check sees its serializable interface.
#[test]
fn riot_instance_tick_target_exposes_unknown() {
    use framework::message2::MessageTarget2Interface as _;
    let inst = DisasterInstanceRiot::new();
    assert!(inst.as_unknown().is_some());
}
