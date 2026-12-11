//! [`changed_input_control_of`]: the input control carried by a change-input-control message.
use super::*;
use framework::message2::{Message2, MessageRef};

struct Ctl;
impl Object for Ctl {}
impl av_iface::ViewInputControlInterface for Ctl {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn get_id(&self) -> u32 {
        42
    }
    fn set_id(&self, _: u32) {
        unreachable!()
    }
    fn get_cursor(&self) -> Option<Rc<dyn av_iface::CursorInterface>> {
        unreachable!()
    }
    fn set_cursor(&self, _: Option<&Rc<dyn av_iface::CursorInterface>>) {
        unreachable!()
    }
    fn set_cursor_by_id(&self, _: u32) {
        unreachable!()
    }
    fn set_window(&self, _: Option<&Rc<dyn av_iface::WinInterface>>) {
        unreachable!()
    }
    fn is_self_scrolling_view(&self) -> bool {
        unreachable!()
    }
    fn should_stack(&self) -> bool {
        unreachable!()
    }
    fn on_character(&self, _: i8) -> bool {
        unreachable!()
    }
    fn on_key_down(&self, _: u32, _: u32) -> bool {
        unreachable!()
    }
    fn on_key_up(&self, _: u32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_down_l(&self, _: i32, _: i32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_down_r(&self, _: i32, _: i32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_up_l(&self, _: i32, _: i32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_up_r(&self, _: i32, _: i32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_move(&self, _: i32, _: i32, _: u32) -> bool {
        unreachable!()
    }
    fn on_mouse_wheel(&self, _: i32, _: i32, _: u32, _: i32) -> bool {
        unreachable!()
    }
    fn on_mouse_exit(&self) -> bool {
        unreachable!()
    }
    fn activate(&self) {
        unreachable!()
    }
    fn deactivate(&self) {
        unreachable!()
    }
    fn am_capturing(&self) -> bool {
        unreachable!()
    }
}

#[test]
fn reads_the_new_control_of_the_message() {
    let c: Rc<dyn av_iface::ViewInputControlInterface> = Rc::new(Ctl);
    let base = Rc::try_unwrap(StandardMessage::new()).ok().expect("fresh message");
    let m = Rc::new(Message2ChangeInputControl { input_control: RefCell::new(None), base });
    m.set_type(164_149_482);
    let mr: MessageRef = m.clone();
    assert!(changed_input_control_of(&mr).is_none());
    *m.input_control.borrow_mut() = Some(c.clone());
    let got = changed_input_control_of(&mr).expect("the +0x50 control");
    assert!(Rc::ptr_eq(&got, &c));
    assert_eq!(got.get_id(), 42);
    // Another message class: none.
    let plain: MessageRef = StandardMessage::new();
    plain.set_type(m.get_type());
    assert!(changed_input_control_of(&plain).is_none());
}
