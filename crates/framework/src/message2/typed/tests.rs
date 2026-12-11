//! The typed face against the raw-ID path of the same server: each typed call must make exactly
//! the server calls the raw one makes (the original's sequence, see the module doc).

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::cast::*;
use crate::message2::{MessageServer2, MessageTarget2Interface, StandardMessage};

crate::message!(Moved = 0x1234_5678 { data1: u32, data2: i32 });
crate::message!(Ping = 0x0000_0099);
crate::message!(Pong = 0x0000_009a { data4: u64 });

/// A target that records (type, data1) of what it receives.
struct Rec(RefCell<Vec<(u32, u64)>>);
impl MessageTarget2Interface for Rec {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.0.borrow_mut().push((msg.get_type(), msg.get_data(1)));
        true
    }
}
fn rec() -> (Rc<Rec>, TargetRef) {
    let r = Rc::new(Rec(RefCell::new(Vec::new())));
    let t: TargetRef = r.clone();
    (r, t)
}

/// A server that records the raw calls it gets.
#[derive(Default)]
struct CallLog(RefCell<Vec<String>>);
impl MessageServer2Interface for CallLog {
    fn message_send(&self, msg: &MessageRef) -> bool {
        self.0.borrow_mut().push(format!(
            "send {:x} d1={} d2={:x} has3={}",
            msg.get_type(),
            msg.get_data(1),
            msg.get_data(2),
            msg.get_has_data(3)
        ));
        true
    }
    fn message_post(&self, msg: &MessageRef, to_front: bool) -> bool {
        self.0.borrow_mut().push(format!("post {:x} {to_front}", msg.get_type()));
        true
    }
    fn add_notification(&self, _t: &TargetRef, ty: u32) -> bool {
        self.0.borrow_mut().push(format!("add {ty:x}"));
        ty != 0x9a
    }
    fn remove_notification(&self, _t: &TargetRef, ty: u32) -> bool {
        self.0.borrow_mut().push(format!("remove {ty:x}"));
        true
    }
    fn general_message_post_to_target(&self, _m: &MessageRef, _t: &TargetRef) -> bool {
        unreachable!()
    }
    fn cancel_general_message_posts_to_target(&self, _t: &TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _n: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _b: bool) {
        unreachable!()
    }
}

#[test]
fn typed_send_is_one_message_send_with_the_type_and_the_slots() {
    let log = CallLog::default();
    assert!(log.send(&Moved { data1: 7, data2: -1 }));
    assert_eq!(*log.0.borrow(), vec!["send 12345678 d1=7 d2=ffffffffffffffff has3=false".to_string()]);
}

#[test]
fn typed_post_passes_the_flag() {
    let log = CallLog::default();
    log.post(&Ping {}, false);
    log.post(&Ping {}, true);
    assert_eq!(*log.0.borrow(), vec!["post 99 false", "post 99 true"]);
}

#[test]
fn typed_send_reaches_a_raw_subscriber_and_raw_send_a_typed_one() {
    let server = MessageServer2::new();
    let (a, ta) = rec();
    let (b, tb) = rec();
    server.add_notification(&ta, 0x1234_5678);
    server.subscribe::<Moved>(&tb);
    server.send(&Moved { data1: 3, data2: 0 });
    let raw = StandardMessage::with_type(0x1234_5678);
    raw.set_data(1, 4);
    server.message_send(&(raw as MessageRef));
    assert_eq!(*a.0.borrow(), vec![(0x1234_5678, 3), (0x1234_5678, 4)]);
    assert_eq!(*b.0.borrow(), *a.0.borrow());
    assert!(server.unsubscribe::<Moved>(&tb));
    server.send(&Moved::default());
    assert_eq!(b.0.borrow().len(), 2, "unsubscribed");
    assert_eq!(a.0.borrow().len(), 3);
}

#[test]
fn subscriptions_add_and_remove_in_declared_order() {
    const S: Subscriptions = crate::subscriptions![Pong, Moved, Ping];
    assert_eq!(S.ids(), &[0x9a, 0x1234_5678, 0x99]);
    assert!(S.contains(0x99) && !S.contains(0x98));
    let log = CallLog::default();
    let (_r, t) = rec();
    // every call is made even after one answers false; the answer is false
    assert!(!S.add(&log, &t));
    assert!(S.remove(&log, &t));
    assert_eq!(*log.0.borrow(), vec!["add 9a", "add 12345678", "add 99", "remove 9a", "remove 12345678", "remove 99"]);
    // also outside a const, and over a `dyn` server
    let dynamic: &dyn MessageServer2Interface = &log;
    assert!(crate::subscriptions![Ping].add(dynamic, &t));
}

fn dispatch(msg: &MessageRef) -> String {
    crate::match_msg!(msg {
        Moved(m) => format!("moved {} {}", m.data1, m.data2),
        Pong(Pong { data4 }) => { format!("pong {data4}") }
        Ping(_) => "ping".to_string(),
        _ => format!("other {:x}", msg.get_type()),
    })
}

#[test]
fn match_msg_takes_the_arm_of_the_type_with_its_data() {
    assert_eq!(dispatch(&make::<Moved>(&Moved { data1: 1, data2: -2 })), "moved 1 -2");
    assert_eq!(dispatch(&make::<Pong>(&Pong { data4: 9 })), "pong 9");
    assert_eq!(dispatch(&make::<Ping>(&Ping {})), "ping");
    assert_eq!(dispatch(&(StandardMessage::with_type(5) as MessageRef)), "other 5");
    // the message as an expression, and as a concrete message
    let raw = StandardMessage::with_type(0x99);
    let got = crate::match_msg!((&*raw) { Ping(_) => 1, _ => 0 });
    assert_eq!(got, 1);
}

// `name @ slot` fields: the field has a name and the slot it travels in stays stated; a field
// without `@` is named after its slot, as before.
crate::message!(
    /// a test message whose fields are named apart from their slots
    Placed = 0x0000_0077 { x @ data2: i32, z @ data3: i32, data4: u32, who @ unknown: dyn crate::Object }
);

/// A COM object: like every class of the original, its interface answers Object (1).
struct Who;
impl crate::Object for Who {
    crate::interfaces! { Who { dyn crate::Object } }
}

#[test]
fn message_named_fields_travel_in_their_slots() {
    let who: Rc<dyn crate::Object> = Rc::new(Who);
    let m = make::<Placed>(&Placed { x: -3, z: 40, data4: 2, who: Some(who.clone()) });
    assert_eq!(m.get_type(), 0x77);
    assert_eq!(m.get_data(2).trunc::<i32>(), -3, "x travels in data2");
    assert_eq!(m.get_data(3), 40, "z travels in data3");
    assert_eq!(m.get_data(4), 2);
    assert!(!m.get_has_data(1), "no field in data1");
    assert!(m.get_unknown().is_some_and(|u| Rc::ptr_eq(&u, &who)), "who travels in the Object slot");
    let back = <Placed as MessageId>::take(&*m).unwrap();
    assert_eq!((back.x, back.z, back.data4), (-3, 40, 2));
    assert!(back.who.is_some_and(|u| Rc::ptr_eq(&u, &who)));
}

fn dispatch2(msg: &MessageRef) -> String {
    crate::match_msg!(msg {
        Moved(m) if m.data1 == 0 => "moved at origin".to_string(),
        Moved(m) => format!("moved {}", m.data1),
        Ping(_) | Pong(_) if msg.get_data(1) == 7 => "ping or pong, 7".to_string(),
        Ping(_) | Pong(_) => { "ping or pong".to_string() }
        _ => "other".to_string(),
    })
}

/// A guard that answers false falls through to the next arm, as the original's
/// `if (type == A && cond) .. else if (type == A) ..` chains do; an or-arm is one compare per type.
#[test]
fn match_msg_guards_and_or_arms_test_in_written_order() {
    assert_eq!(dispatch2(&make::<Moved>(&Moved { data1: 0, data2: 0 })), "moved at origin");
    assert_eq!(dispatch2(&make::<Moved>(&Moved { data1: 5, data2: 0 })), "moved 5", "a false guard falls through");
    assert_eq!(dispatch2(&make::<Ping>(&Ping {})), "ping or pong");
    assert_eq!(dispatch2(&make::<Pong>(&Pong { data4: 1 })), "ping or pong");
    let p = StandardMessage::with_type(0x9a);
    p.set_data(1, 7);
    assert_eq!(dispatch2(&(p as MessageRef)), "ping or pong, 7");
    assert_eq!(dispatch2(&(StandardMessage::with_type(1) as MessageRef)), "other");
}
