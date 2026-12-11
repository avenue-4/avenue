//! Covers the `DoMessage` branches that only update fields. Message `650523459` sets `f108` to 1, and message `650523461` sets `f108` to 0. Message `-1497917951`, when `f5c` is non-zero, copies the payload's `f0` into `f60` and its `f4` into `f64`. Also covers the message-target-2 interface returned by the interface lookup.
use super::*;
use framework::message2::{Message2, MessageRef, StandardMessage};

fn msg(t: u32) -> MessageRef {
    let m = StandardMessage::new();
    m.set_type(t);
    m
}

#[test]
fn member_branches_and_face() {
    let mm = ModelMaker::new_rc();
    assert!(mm.do_message(&msg(0x26c6_3343)));
    assert_eq!(mm.tutorial_restart.get(), 1);
    assert!(mm.do_message(&msg(0x26c6_3345)));
    assert_eq!(mm.tutorial_restart.get(), 0);

    mm.flag_5c.set(1);
    let old = [3i32, 1];
    let new = [5i32, 2];
    let m = msg(0xa6b7_9601);
    m.set_data(1, old.as_ptr() as u64);
    m.set_data(2, new.as_ptr() as u64);
    assert!(mm.do_message(&m));
    assert_eq!((mm.pending_zoom.get(), mm.pending_rotation.get()), (5, 2));
    // Message 0xa6b79602 with the `f5c` flag set does nothing; the handler returns early.
    let m = msg(0xa6b7_9602);
    m.set_data(2, new.as_ptr() as u64);
    let before = (mm.new_zoom.get(), mm.zoom.get());
    assert!(mm.do_message(&m));
    assert_eq!((mm.new_zoom.get(), mm.zoom.get()), before);
    // An unknown type: true, no change.
    assert!(mm.do_message(&msg(0x1234_5678)));

    assert!(
        framework::object::role::<dyn framework::message2::MessageTarget2Interface, _>(&mm).is_some(),
        "0x452294aa face"
    );
}
