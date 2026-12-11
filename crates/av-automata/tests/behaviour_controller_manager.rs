//! Behaviour tests of AutomataControllerManager's COM faces.

use std::rc::Rc;

use av_automata::automata_controller::AutomataControllerManager;
use framework::Object;
use framework::message2::MessageTarget2Interface;

/// Answers the message-target interface query (interface ID `0x452294aa`) with the subobject at offset `0x10` in the manager, the same target it subscribes to `SL::spMS2` and the ATM with, and returns that same one each time. The returned reference is added to the reference count.
/// Lets whoever holds the manager reach its message target through the interface lookup.
#[test]
fn answers_its_message_target_face() {
    let m = AutomataControllerManager::new();
    assert!(
        <AutomataControllerManager as Object>::interface_ids().contains(&0x4522_94aa),
        "InterfaceLookup 0x452294aa"
    );
    let a = framework::object::RoleLookup::role::<dyn MessageTarget2Interface>(&m).expect("cIGZMessageTarget2 face");
    let b = framework::object::RoleLookup::role::<dyn MessageTarget2Interface>(&m).expect("cIGZMessageTarget2 face");
    assert!(Rc::ptr_eq(&a, &b), "the same +0x10 subobject");
}
