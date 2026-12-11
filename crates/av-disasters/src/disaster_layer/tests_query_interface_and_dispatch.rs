use super::*;
use framework::message2::Message2 as _;
use framework::message2::StandardMessage;
fn dispatch(ty: u32, kind: u64, key: u64) -> framework::message2::MessageRef {
    let m = StandardMessage::with_type(ty);
    m.set_data(1, kind);
    m.set_data(2, key);
    m
}

/// Behaviour: `DoMessage` routes the four dispatch message types to [`DoDispatchMessage`]. A fire dispatch starts its timer on `0xe94671ec` and stops it on `0x894671f6`. Every other message type except `0x99ef1143` is ignored, and the handler returns true.
/// Within dispatch, data1 value 5 denotes the fire map, and a new key gets a fresh timer.
/// Why: the `match_msg!` form of `DoMessage` must accept exactly the same message types as the reference comparison chain.
#[test]
fn do_message_routes_the_dispatch_types() {
    let layer = DisasterLayer::new();
    assert!(layer.do_message(&dispatch(0xe946_71ec, 5, 42)));
    assert!(layer.st.borrow().fire_timers.get(&42).is_some_and(super::LayerTimer::is_running), "0xe94671ec starts");
    assert!(layer.do_message(&dispatch(0x8946_71f6, 5, 42)));
    assert!(layer.st.borrow().fire_timers.get(&42).is_some_and(|t| !t.is_running()), "0x894671f6 stops");
    assert!(layer.do_message(&dispatch(0xe946_71eb, 6, 7)));
    assert!(layer.st.borrow().police_timers.contains_key(&7), "0xe94671eb reaches DoDispatchMessage");
    assert!(layer.do_message(&dispatch(0xe946_71ee, 5, 9)), "0xe94671ee is outside the range");
    assert!(layer.do_message(&dispatch(0x8946_71f7, 5, 9)));
    assert!(!layer.st.borrow().fire_timers.contains_key(&9));
}
