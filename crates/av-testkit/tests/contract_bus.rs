//! Contract tests of the message bus (MessageServer2) and of the typed message API over it,
//! through the test facade only (docs/CONTRACT-TESTS.md, docs/ARCHITECTURE-TARGET.md section 3).
//!
//! The server's own tests pin the behaviour every subscriber of the game relies on; the typed
//! tests check that the catalog's send/post/subscribe make the same server calls as the raw IDs.

use av_testkit::api::msg::{CityPostInit, DisasterBegun, OccupantInserted, OccupantRemoved};
use av_testkit::api::*;
use av_testkit::original;

/// Delivers to the type's subscribers in the order they subscribed, then to the type-0 subscribers (every message), and returns true; a type nobody subscribed to still reaches the type-0 ones.
/// Why: the listeners of one message run in subscription order (an advisor's update before the UI that reads it), and a type-0 listener sees everything after the specific ones.
#[test]
fn send_reaches_the_subscribers_in_order_then_the_type_0_ones() {
    let order = original!("cGZMessageServer2::MessageSend", "the type's list front to back, then the list of type 0");
    let wildcard = original!("cGZMessageServer2::MessageSend", "the find repeats with type 0 unless the type is 0");

    let w = World::builder().bus().build();
    let (a, b, all) = (w.probe("a"), w.probe("b"), w.probe("all"));
    let ms2 = w.ms2();
    ms2.add_notification(&b.target(), 0x1000);
    ms2.add_notification(&all.target(), 0);
    ms2.add_notification(&a.target(), 0x1000);
    assert!(w.send(0x1000, Msg::new()), "{order}");
    assert_eq!(w.deliveries(), vec![("b", 0x1000), ("a", 0x1000), ("all", 0x1000)], "{order}");

    w.clear_deliveries();
    assert!(w.send(0x2000, Msg::new()), "{wildcard}");
    w.send(0, Msg::new());
    assert_eq!(w.deliveries(), vec![("all", 0x2000), ("all", 0)], "{wildcard}");
}

/// Subscribing a target twice to one type leaves one subscription: it gets the message once, and one `RemoveNotification` ends it.
/// Why: Init and a later re-subscribe of the same class (a city reload) must not double its handlers.
#[test]
fn a_repeated_subscription_is_one() {
    let once = original!("cGZMessageServer2::AddNotification", "a target already in the list is not added again");

    let w = World::builder().bus().build();
    let p = w.probe("p");
    let ms2 = w.ms2();
    assert!(ms2.add_notification(&p.target(), 0x1000));
    assert!(ms2.add_notification(&p.target(), 0x1000), "{once}");
    w.send(0x1000, Msg::new());
    assert_eq!(w.deliveries(), vec![("p", 0x1000)], "{once}");
    ms2.remove_notification(&p.target(), 0x1000);
    assert!(w.subscriptions(&p).is_empty(), "{once}");
}

/// `MessagePost` delivers nothing until the server's tick. A post with the flag true goes to the front of the queue, false to the back; the tick sends them front to back. Returns true.
/// Why: posted messages (the disaster layer's begin/end, the occupant messages) reach their listeners on the next frame, after the poster returns; the urgent ones jump the queue.
#[test]
fn post_waits_for_the_tick_and_a_front_post_jumps_the_queue() {
    let queued = original!("cGZMessageServer2::MessagePost", "the flag picks PushFront, else PushBack");
    let tick = original!("cGZMessageServer2::OnTick", "each queued message is MessageSend from the front");

    let mut w = World::builder().bus().build();
    let p = w.probe("p");
    for id in [0x1001, 0x1002, 0x1003] {
        w.ms2().add_notification(&p.target(), id);
    }
    assert!(w.post(0x1001, Msg::new()), "{queued}");
    assert!(w.post(0x1002, Msg::new()), "{queued}");
    assert!(w.ms2().message_post(&Msg::new().message(0x1003), true), "{queued}");
    assert!(w.deliveries().is_empty(), "{queued}");
    w.tick(1);
    assert_eq!(w.deliveries(), vec![("p", 0x1003), ("p", 0x1001), ("p", 0x1002)], "{tick}");
}

/// The targets of one `MessageSend` are fixed before the first is called: a target a listener unsubscribes still gets this message, and one it subscribes does not; both changes hold for the next message.
/// Why: a listener that ends its own subscription (a tool done after one click, the disaster layer ending its damage assessment) must not cut off the listeners after it.
#[test]
fn the_targets_of_a_send_are_fixed_before_the_first_is_called() {
    let fixed =
        original!("cGZMessageServer2::MessageSend", "DoMessage walks the vector filled before the lock was released");

    let w = World::builder().bus().build();
    let (first, second, late) = (w.probe("first"), w.probe("second"), w.probe("late"));
    let ms2 = w.ms2();
    {
        let (ms2, second, late) = (ms2.clone(), second.target(), late.target());
        first.on_message(move |_| {
            ms2.remove_notification(&second, 0x1000);
            ms2.add_notification(&late, 0x1000);
        });
    }
    ms2.add_notification(&first.target(), 0x1000);
    ms2.add_notification(&second.target(), 0x1000);
    w.send(0x1000, Msg::new());
    assert_eq!(w.deliveries(), vec![("first", 0x1000), ("second", 0x1000)], "{fixed}");
    assert_eq!(w.subscriptions(&late), vec![0x1000], "{fixed}");
    assert!(w.subscriptions(&second).is_empty(), "{fixed}");
}

/// A typed post of a catalog message is the raw post of its ID with the same slots: the subscriber of the raw ID gets it, with data 1..4 and the `Object` where the sender put them.
/// Why: this is the shape every typed sender uses. In the migration typed senders and raw receivers (and the reverse) coexist; a typed send that differed from the raw one in any slot would break the unmigrated side.
#[test]
fn a_typed_post_is_the_raw_post_of_the_catalog_id() {
    let shape = original!(
        "cSC4DisasterLayer::DisasterHasBegun",
        "SetType(0xca1b1e64), SetData1..4, SetIGZUnknown, MessagePost(msg, 0)"
    );

    let mut w = World::builder().bus().build();
    let p = w.probe("p");
    w.ms2().add_notification(&p.target(), <av_api::msg::DisasterBegun as av_api::msg::MessageId>::ID);
    let instance: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(7);
    let posted = DisasterBegun {
        ongoing: 1,
        x: 64,
        z: 128,
        id: 7,
        instance: Some(framework::concrete_slot::published::<dyn DisasterInstance>(instance)),
    };
    assert!(w.ms2().post(&posted, false), "{shape}");
    assert_eq!(DisasterBegun::ID, 0xca1b_1e64, "{shape}");
    let sent = w.sent();
    assert_eq!(sent.len(), 1, "{shape}");
    assert!(sent[0].posted && sent[0].id == 0xca1b_1e64, "{shape}");
    assert_eq!([sent[0].data(1), sent[0].data(2), sent[0].data(3), sent[0].data(4)], [1, 64, 128, 7], "{shape}");
    assert_eq!(sent[0].unknown::<dyn DisasterInstance>().map(|i| i.get_id()), Some(7), "{shape}");
    // the same message read back as its catalog type
    let back = sent[0].take::<DisasterBegun>().expect("the type is 0xca1b1e64");
    assert_eq!((back.ongoing, back.id), (1, 7), "{shape}");
    assert!(sent[0].take::<CityPostInit>().is_none(), "another ID");

    w.tick(1);
    assert_eq!(w.deliveries(), vec![("p", 0xca1b_1e64)], "{shape}");
}

/// A subscription list makes `AddNotification` for each catalog type in the order written, and `RemoveNotification` for each in the same order; subscribe/unsubscribe of one type is one call; a typed send reaches the target subscribed by type.
/// Why: the list replaces the 73 raw arrays; it must make exactly the calls they made.
#[test]
fn a_subscription_list_adds_and_removes_each_type_in_order() {
    let add =
        original!("cSC4DisasterLayer::StartDamageAssessment", "AddNotification of each type of the list, in order");
    let remove =
        original!("cSC4DisasterLayer::EndDamageAssessment", "RemoveNotification of the same types, in the same order");
    const LIST: Subscriptions = subscriptions![OccupantRemoved, OccupantInserted, CityPostInit];
    assert_eq!(LIST.ids(), &[0x99ef_1143, 0x99ef_1142, 0x26d3_1ec1], "{add}");

    let w = World::builder().bus().build();
    let p = w.probe("p");
    assert!(LIST.add(&*w.ms2(), &p.target()), "{add}");
    assert_eq!(w.subscriptions(&p), vec![0x26d3_1ec1, 0x99ef_1142, 0x99ef_1143], "{add}");
    w.ms2().send(&CityPostInit::default());
    assert_eq!(w.deliveries(), vec![("p", 0x26d3_1ec1)], "{add}");

    assert!(LIST.remove(&*w.ms2(), &p.target()), "{remove}");
    assert!(w.subscriptions(&p).is_empty(), "{remove}");
    assert!(w.ms2().subscribe::<OccupantInserted>(&p.target()), "{add}");
    assert_eq!(w.subscriptions(&p), vec![0x99ef_1142], "{add}");
    assert!(w.ms2().unsubscribe::<OccupantInserted>(&p.target()), "{remove}");
    assert!(w.subscriptions(&p).is_empty(), "{remove}");
}

/// A `DoMessage` written with `match_msg!` takes the arm of the message's type with the typed data, and the `_` arm for any other type. An unhandled type returns without touching the message.
/// Why: the typed dispatch replaces 235 raw `get_type()` compares; the arm taken must match the existing behaviour for every type, and the rest fall through.
#[test]
fn match_msg_takes_the_arm_of_the_type() {
    let arms = original!("cSC4DisasterLayer::DoMessage", "GetType compared with each handled type in turn");

    let w = World::builder().bus().build();
    let p = w.probe("p");
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let log = log.clone();
        p.on_message(move |m| {
            let what = match_msg!((m) {
                DisasterBegun(d) => format!("begun {}", d.ongoing),
                CityPostInit(_) => "city".to_string(),
                _ => format!("other {:x}", m.get_type()),
            });
            log.borrow_mut().push(what);
        });
    }
    w.ms2().add_notification(&p.target(), 0);
    w.ms2().send(&DisasterBegun { ongoing: 3, ..Default::default() });
    w.ms2().send(&CityPostInit::default());
    w.send(0x1234, Msg::new());
    assert_eq!(*log.borrow(), vec!["begun 3", "city", "other 1234"], "{arms}");
}
