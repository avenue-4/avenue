use super::*;

struct TestTarget {
    received: Vec<MessageType>,
}

impl TestTarget {
    fn new() -> Self {
        Self { received: Vec::new() }
    }
}

impl Object for TestTarget {}

impl MessageTarget2Interface for TestTarget {
    fn do_message(&mut self, msg: &dyn Message2) -> bool {
        self.received.push(msg.get_type());
        true
    }
}

#[test]
fn test_send_dispatches_to_subscriber() {
    let mut server = MessageServer2::new();
    server.add_notification(Box::new(TestTarget::new()), 42);

    let msg = StandardMessage::new(42);
    server.message_send(&msg);

    let targets = server.subscribers.get(&42).unwrap();
    assert_eq!(targets.len(), 1);
}

#[test]
fn test_post_and_tick() {
    let mut server = MessageServer2::new();
    server.add_notification(Box::new(TestTarget::new()), 99);
    server.message_post(Box::new(StandardMessage::new(99)), false);
    assert_eq!(server.message_queue.len(), 1);
    server.on_tick();
    assert_eq!(server.message_queue.len(), 0);
}

/// The scaffold answers no interface (no `Rc` identity to hand out).
#[test]
fn scaffold_answers_no_face() {
    let m = std::rc::Rc::new(StandardMessage::new(7));
    assert!(m.clone().by_id(IID_IGZMESSAGE2).is_none());
    assert!(m.clone().by_id(crate::object::IID_OBJECT).is_none());
    let s = std::rc::Rc::new(MessageServer2::new());
    assert!(s.clone().by_id(IID_IGZMESSAGESERVER2).is_none());
}

use std::cell::RefCell;
use std::rc::Rc;

/// One delivery seen by a [`LogTarget`]: (target name, message type, data1, data2, data3).
type Delivery = (&'static str, MessageType, u64, u64, u64);

/// A target that appends every message it receives to a log shared with the test.
struct LogTarget {
    name: &'static str,
    log: Rc<RefCell<Vec<Delivery>>>,
}

impl Object for LogTarget {}

impl MessageTarget2Interface for LogTarget {
    fn do_message(&mut self, msg: &dyn Message2) -> bool {
        self.log.borrow_mut().push((self.name, msg.get_type(), msg.get_data1(), msg.get_data2(), msg.get_data3()));
        true
    }
}

fn logger(name: &'static str, log: &Rc<RefCell<Vec<Delivery>>>) -> Box<dyn MessageTarget2Interface> {
    Box::new(LogTarget { name, log: log.clone() })
}

/// A new message has its type and all three data fields zero; each setter changes only its field.
#[test]
fn standard_message_fields() {
    let mut m = StandardMessage::new(0x1234);
    assert_eq!((m.get_type(), m.get_data1(), m.get_data2(), m.get_data3()), (0x1234, 0, 0, 0));
    m.set_data1(1);
    m.set_data2(u64::MAX);
    m.set_data3(3);
    m.set_type(9);
    assert_eq!((m.get_type(), m.get_data1(), m.get_data2(), m.get_data3()), (9, 1, u64::MAX, 3));
    m.set_data2(0);
    assert_eq!((m.get_data1(), m.get_data2(), m.get_data3()), (1, 0, 3));
}

/// The convenience alias names the same concrete message type.
#[test]
fn standard_alias_is_the_same_type() {
    let m: Message2Standard = StandardMessage::new(5);
    assert_eq!(m.get_type(), 5);
}

/// A send delivers the message, with its data, to the exact-type subscribers in subscription
/// order, then to the catch-all (type 0) subscribers; subscribers of other types see nothing.
#[test]
fn send_reaches_exact_then_catch_all_in_order() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut server = MessageServer2::new();
    assert!(server.add_notification(logger("all", &log), 0));
    assert!(server.add_notification(logger("first", &log), 42));
    assert!(server.add_notification(logger("other", &log), 43));
    assert!(server.add_notification(logger("second", &log), 42));
    let mut m = StandardMessage::new(42);
    m.set_data1(10);
    m.set_data2(20);
    m.set_data3(30);
    assert!(server.message_send(&m));
    assert_eq!(*log.borrow(), [("first", 42, 10, 20, 30), ("second", 42, 10, 20, 30), ("all", 42, 10, 20, 30)]);
}

/// A type-0 message is delivered once to the catch-all subscribers, not twice.
#[test]
fn type_zero_message_is_delivered_once() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut server = MessageServer2::new();
    server.add_notification(logger("all", &log), 0);
    server.add_notification(logger("seven", &log), 7);
    assert!(server.message_send(&StandardMessage::new(0)));
    assert_eq!(*log.borrow(), [("all", 0, 0, 0, 0)]);
}

/// Sending with nobody subscribed still succeeds.
#[test]
fn send_without_subscribers_succeeds() {
    let mut server = MessageServer2::default();
    assert!(server.message_send(&StandardMessage::new(1)));
    assert!(server.subscribers.is_empty());
}

/// Posting only queues: nothing is delivered until the tick, which drains the queue front to
/// back; `push_front` jumps the queue.
#[test]
fn post_queues_until_tick_and_front_jumps_queue() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut server = MessageServer2::new();
    server.add_notification(logger("all", &log), 0);
    let msg = |t: MessageType, d: u64| {
        let mut m = StandardMessage::new(t);
        m.set_data1(d);
        Box::new(m)
    };
    server.message_post(msg(1, 100), false);
    server.message_post(msg(2, 200), false);
    server.message_post(msg(3, 300), true);
    assert!(log.borrow().is_empty());
    assert_eq!(server.message_queue.len(), 3);
    assert!(server.on_tick());
    assert_eq!(*log.borrow(), [("all", 3, 300, 0, 0), ("all", 1, 100, 0, 0), ("all", 2, 200, 0, 0)]);
    assert!(server.message_queue.is_empty());
}

/// Every tick counts, with or without queued messages, and a drained queue delivers nothing more.
#[test]
fn tick_counts_and_is_idempotent_when_empty() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut server = MessageServer2::new();
    server.add_notification(logger("t", &log), 5);
    assert_eq!(server.tick_count, 0);
    server.message_post(Box::new(StandardMessage::new(5)), false);
    assert!(server.on_tick());
    assert!(server.on_tick());
    assert!(server.on_tick());
    assert_eq!(server.tick_count, 3);
    assert_eq!(log.borrow().len(), 1);
}

/// The same target type may subscribe to several types; each subscription is its own entry.
#[test]
fn subscriptions_are_kept_per_type() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut server = MessageServer2::new();
    server.add_notification(logger("a", &log), 1);
    server.add_notification(logger("a", &log), 2);
    server.add_notification(logger("b", &log), 2);
    assert_eq!(server.subscribers[&1].len(), 1);
    assert_eq!(server.subscribers[&2].len(), 2);
    server.message_send(&StandardMessage::new(2));
    server.message_send(&StandardMessage::new(1));
    assert_eq!(*log.borrow(), [("a", 2, 0, 0, 0), ("b", 2, 0, 0, 0), ("a", 1, 0, 0, 0)]);
}

/// By default a target is its own identity and is not a `message2` target.
#[test]
fn target_defaults_identity_and_no_message2_face() {
    let t = TestTarget::new();
    assert_eq!(t.target_identity(), std::ptr::from_ref(&t).cast::<()>());
    assert!(t.as_message2_target().is_none());
    let other = TestTarget::new();
    assert_ne!(t.target_identity(), other.target_identity());
    assert!(t.received.is_empty());
}

/// A boxed target records what the server hands it.
#[test]
fn test_target_records_types() {
    let mut t = TestTarget::new();
    assert!(t.do_message(&StandardMessage::new(11)));
    assert!(t.do_message(&StandardMessage::new(12)));
    assert_eq!(t.received, [11, 12]);
}
