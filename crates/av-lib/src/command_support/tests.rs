use super::*;
use framework::object::RoleLookup as _;

struct Fake {
    refs: Cell<u32>,
    finals: Cell<u32>,
}

impl CommandSystemSupport for Fake {
    fn ref_count_cell(&self) -> &Cell<u32> {
        &self.refs
    }
    fn final_release(&self) {
        self.finals.set(self.finals.get() + 1);
    }
}

/// The interface lookup only accepts the interface ID `0x452294aa`; any other ID returns zero.
/// Releasing when the reference count is below 2 calls `FinalRelease` without decrementing the count.
#[test]
fn query_interface_and_release_follow_the_machine_code() {
    let f = Fake { refs: Cell::new(0), finals: Cell::new(0) };
    assert!(f.query_interface(1).is_none());
    assert_eq!(f.refs.get(), 0);
    assert!(f.query_interface(IID_GZ_COMMAND_SYSTEM_SUPPORT).is_some());
    assert_eq!(f.refs.get(), 1);
    assert_eq!(f.add_ref(), 2);
    assert_eq!(f.release(), 1);
    assert_eq!(f.release(), 0);
    assert_eq!((f.refs.get(), f.finals.get()), (1, 1));
}

struct NullTimer;
impl CommandTimer for NullTimer {
    fn is_timer_running(&self) -> bool {
        false
    }
    fn start(&mut self) {}
    fn get_elapsed_time(&self) -> u32 {
        0
    }
    fn restart(&mut self) {}
    fn delay(&mut self, _: u32) {}
    fn stop(&mut self) {}
}
struct Canvas;
impl CommandCanvas for Canvas {
    fn last_cursor_position_x(&self) -> i32 {
        11
    }
    fn last_cursor_position_y(&self) -> i32 {
        22
    }
}
struct Rec(RefCell<Vec<String>>);
impl framework::message2::MessageTarget2Interface for Rec {
    fn do_message(&self, m: &MessageRef) -> bool {
        let key = m
            .query_message_face(graphic::simgl::canvas_message::IID_IGZKEYMESSAGE)
            .and_then(|f| f.role::<dyn KeyMessageInterface>());
        let mouse = m
            .query_message_face(graphic::simgl::canvas_message::IID_IGZMOUSEMESSAGE)
            .and_then(|f| f.role::<dyn MouseMessageInterface>());
        let s = if let Some(k) = key {
            format!("key {} {} {}", k.event_type(), k.key().cast_signed(), k.key_flags())
        } else if let Some(k) = mouse {
            let (x, y) = k.position();
            format!("mouse {} {} {} {} {}", k.event_type(), x, y, k.key_flags(), k.wheel_delta())
        } else {
            "?".into()
        };
        self.0.borrow_mut().push(s);
        true
    }
}

/// `GenerateInputEvent` maps each input to an event code: key up is 6, key down is 5, and cursor-key up and down are both 7.
/// A stroke is sent as key down, then the character, then key up. The character is lowercased unless bit 0 of the flags is set, and UTF-8 text is sent one byte at a time, each sign-extended.
/// A wheel event is code 14, with the fourth argument used as the delta.
#[test]
fn generate_input_event_follows_the_machine_code() {
    let sup = WinCommandSystemSupport::new(None, Box::new(NullTimer));
    let rec = Rc::new(Rec(RefCell::new(Vec::new())));
    *sup.input_target.borrow_mut() = Some(rec.clone());
    *sup.canvas.borrow_mut() = Some(Rc::new(Canvas));
    let run = |ty, act, a4, a5, fl| {
        sup.generate_input_event(ty, act, a4, a5, fl);
        rec.0.borrow_mut().drain(..).collect::<Vec<_>>().join("; ")
    };
    assert_eq!(run(1, 1, 65, 0, 0), "key 5 65 0; key 4 97 0; key 6 65 0");
    assert_eq!(run(1, 1, 65, 0, 1), "key 5 65 1; key 4 65 1; key 6 65 1");
    assert_eq!(run(1, 1, 65, 66, 0), "key 5 65 0; key 4 66 0; key 6 65 0");
    assert_eq!(run(2, 1, 0, 0, 3), "mouse 7 11 22 3 0; mouse 7 11 22 3 0");
    assert_eq!(run(3, 1, 0xe9, 0, 0), "key 4 -61 0; key 4 -87 0");
    assert_eq!(run(5, 0, -120, 0, 2), "mouse 14 11 22 2 -120");
    assert_eq!(run(1, 4, 65, 0, 0), "");
    assert_eq!(run(2, 4, 65, 0, 0), "");
    assert_eq!(run(6, 1, 65, 0, 0), "");
    // Moving the cursor with its counter reset to zero sends nothing.
    assert_eq!(run(4, 0, 5, 6, 0), "");
}
