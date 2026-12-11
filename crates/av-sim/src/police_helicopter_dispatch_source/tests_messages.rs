//! The messages the source reacts to: occupants coming and going, and the dispatch life cycle.
use super::tests_support::*;
use super::*;
use av_testkit::{FakeValue, Msg};

const OCCUPANT_INSERTED: u32 = 0x99ef_1142;
const OCCUPANT_REMOVED: u32 = 0x99ef_1143;
const DISPATCH_BEGUN: u32 = 0xe946_71eb;
const DISPATCH_ACTIVATED: u32 = 0xe946_71ec;
const DISPATCH_DEACTIVATED: u32 = 0xe946_71ed;
const DISPATCH_ENDED: u32 = 0x8946_71f6;

/// Behaviour: the source listens to the six message types of the original. Why: the original's init subscribes to exactly these ids.
#[test]
fn message_ids_are_the_originals() {
    assert_eq!(MSG_OCCUPANT_INSERTED, OCCUPANT_INSERTED);
    assert_eq!(MSG_OCCUPANT_REMOVED, OCCUPANT_REMOVED);
    assert_eq!(MSG_DISPATCH_BEGIN, DISPATCH_BEGUN);
    assert_eq!(MSG_DISPATCH_ACTIVATED, DISPATCH_ACTIVATED);
    assert_eq!(MSG_DISPATCH_DEACTIVATED, DISPATCH_DEACTIVATED);
    assert_eq!(MSG_DISPATCH_END, DISPATCH_ENDED);
}

/// Behaviour: an inserted building with vehicles becomes a station. Why: the insert message calls the occupant insert handling and the original answers true.
#[test]
fn insert_message_adds_a_station() {
    let s = Source::new();
    let a = with_count(0, 0, 2);
    assert!(send(&s, OCCUPANT_INSERTED, &occupant_msg(&a)));
    assert!(listed(&s, &a));
    assert_eq!(stored(&a, PROP_DISPATCH_FIRST_INDEX), Some(1));
}

/// Behaviour: a removed building leaves the list. Why: the remove message calls the occupant remove handling.
#[test]
fn remove_message_drops_a_station() {
    let s = Source::new();
    let a = with_count(0, 0, 2);
    assert!(send(&s, OCCUPANT_INSERTED, &occupant_msg(&a)));
    assert!(send(&s, OCCUPANT_REMOVED, &occupant_msg(&a)));
    assert!(!listed(&s, &a));
}

/// Behaviour: occupants carrying the ignore property are skipped on insert and still answered true. Why: the original returns 1 before the handler when the holder has that property.
#[test]
fn flagged_occupants_are_not_inserted() {
    let s = Source::new();
    let a = with_count(0, 0, 2).with(PROP_IGNORED_OCCUPANT, FakeValue::Bool(true));
    assert!(send(&s, OCCUPANT_INSERTED, &occupant_msg(&a)));
    assert!(!listed(&s, &a));
    assert_eq!(s.next_dispatch_index.get(), 1);
}

/// Behaviour: occupants carrying the ignore property are skipped on removal too. Why: the same check guards the remove message.
#[test]
fn flagged_occupants_are_not_removed() {
    let s = Source::new();
    let a = with_count(0, 0, 2).with(PROP_IGNORED_OCCUPANT, FakeValue::Bool(true));
    push(&s, &a);
    assert!(send(&s, OCCUPANT_REMOVED, &occupant_msg(&a)));
    assert!(listed(&s, &a));
}

/// Behaviour: a dispatch end message of this source's type returns the vehicle. Why: the original compares the first data value with the dispatch type and calls the end handler with the second.
#[test]
fn end_message_returns_the_vehicle() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    r.dm.infos.borrow_mut().insert(7, (Some(a.occupant()), 6));
    assert!(send(&s, DISPATCH_ENDED, &dispatch_msg(7)));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b11));
}

/// Behaviour: dispatches of another type are ignored but the message is still answered true. Why: the original returns 1 without calling a handler when the type differs.
#[test]
fn other_dispatch_types_are_ignored() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    r.dm.infos.borrow_mut().insert(7, (Some(a.occupant()), 6));
    let m = Msg::new().data(1, u64::from(DISPATCH_TYPE + 1)).data(2, 7);
    assert!(send(&s, DISPATCH_ENDED, &m));
    assert!(r.dm.asked.borrow().is_empty());
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b01));
}

/// Behaviour: a dispatch begin message does nothing visible. Why: the original's begin handler is empty.
#[test]
fn begin_message_is_answered_without_effect() {
    let r = rig();
    let s = Source::new();
    assert!(send(&s, DISPATCH_BEGUN, &dispatch_msg(2)));
    assert!(r.dm.asked.borrow().is_empty());
}

/// Behaviour: activated and deactivated messages look up the dispatch. Why: the original routes both to the activation handler, which asks the manager for the info.
#[test]
fn activation_messages_look_up_the_dispatch() {
    let r = rig();
    let s = Source::new();
    assert!(send(&s, DISPATCH_ACTIVATED, &dispatch_msg(5)));
    assert!(send(&s, DISPATCH_DEACTIVATED, &dispatch_msg(6)));
    assert_eq!(*r.dm.asked.borrow(), vec![5, 6]);
}

/// Behaviour: any other message is not handled. Why: the original's switch returns 0 for ids it does not know.
#[test]
fn unknown_messages_are_not_handled() {
    let s = Source::new();
    assert!(!send(&s, 0x1234_5678, &Msg::new()));
}
