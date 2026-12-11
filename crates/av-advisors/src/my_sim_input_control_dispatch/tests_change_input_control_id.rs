//! Reads the control id for a `ChangeInputControl` message: returns the view's current control when the address matches, otherwise falls back to the resolver installed on the message.
use super::*;
use framework::message2::{Message2, StandardMessage};

/// A change-input-control message: a standard message carrying the new control in `control`,
/// answered through the `ViewInputControlInterface` face (what the app's message class does).
struct ChangeMsg {
    base: StandardMessage,
    control: Rc<dyn ViewInputControlInterface>,
}

impl Message2 for ChangeMsg {
    framework::delegate! { to self.base;
        fn get_type(&self) -> u32;
        fn set_type(&self, t: u32);
        fn get_has_data(&self, n: usize) -> bool;
        fn get_data(&self, n: usize) -> u64;
        fn set_data(&self, n: usize, v: u64);
        fn get_string(&self) -> Option<String>;
        fn set_string(&self, s: Option<String>);
        fn get_unknown(&self) -> Option<Rc<dyn Object>>;
        fn set_unknown(&self, u: Option<Rc<dyn Object>>);
    }
    fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
        (iid == <dyn ViewInputControlInterface as framework::object::InterfaceId>::IID)
            .then(|| framework::answer!(dyn ViewInputControlInterface, self.control.clone()))
    }
}

#[test]
fn new_control_id_reads_the_control_of_the_message() {
    let d = MySimInputControlDispatch::new(
        None,
        Box::new(crate::my_sim::MySimTimer(av_win::controls::value_support::Timer::new(4))),
    );
    let other = MySimInputControlDispatch::new(
        None,
        Box::new(crate::my_sim::MySimTimer(av_win::controls::value_support::Timer::new(4))),
    );
    other.base.id.set(1_222_812_152);
    let other: Rc<dyn ViewInputControlInterface> = other;
    let base = Rc::try_unwrap(StandardMessage::new()).ok().expect("fresh message");
    let m: MessageRef = Rc::new(ChangeMsg { base, control: other.clone() });
    let addr = Rc::as_ptr(&other).cast::<()>() as u64;
    assert_eq!(new_control_id(&d, &m, addr), 1_222_812_152);
}
