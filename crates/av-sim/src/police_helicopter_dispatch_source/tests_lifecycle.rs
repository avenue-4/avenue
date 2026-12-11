//! Init and shutdown: the services the source holds, its registration and its subscriptions.
use super::tests_support::*;
use super::*;
use av_testkit::Msg;

/// The six subscribed message types, ascending.
const SUBSCRIBED: [u32; 6] = [0x8946_71f6, 0x99ef_1142, 0x99ef_1143, 0xe946_71eb, 0xe946_71ec, 0xe946_71ed];

/// Behaviour: init takes the city and the message server, subscribes to the six messages and registers with the dispatch manager. Why: the original does exactly this on the first call.
#[test]
fn init_takes_services_and_registers() {
    let r = rig();
    let s = Source::new();
    assert!(s.init());
    assert!(s.initialized.get());
    assert!(s.city.borrow().is_some());
    assert!(s.ms2.borrow().is_some());
    assert_eq!(r.dm.registered.get(), 1);
    assert_eq!(r.w.subscriptions(&s), SUBSCRIBED.to_vec());
}

/// Behaviour: a second init does nothing. Why: the original returns early once its init flag is set.
#[test]
fn second_init_is_a_no_op() {
    let r = rig();
    let s = Source::new();
    assert!(s.init());
    assert!(s.init());
    assert_eq!(r.dm.registered.get(), 1);
}

/// Behaviour: messages sent on the bus reach the source after init. Why: the source subscribed to the dispatch end message.
#[test]
fn bus_messages_reach_the_source_after_init() {
    let r = rig();
    let s = Source::new();
    let a = station(0, 0, 2, 0b01, 5);
    r.dm.infos.borrow_mut().insert(7, (Some(a.occupant()), 6));
    assert!(s.init());
    r.w.send(MSG_DISPATCH_END, Msg::new().data(1, u64::from(DISPATCH_TYPE)).data(2, 7));
    assert_eq!(stored(&a, PROP_DISPATCH_AVAILABLE_MASK), Some(0b11));
}

/// Behaviour: shutdown unregisters, empties the station list and lets go of the city and the server. Why: the original unregisters from the dispatch manager, has the occupant manager release the list, removes the subscriptions and drops both references.
#[test]
fn shutdown_releases_everything() {
    let r = rig();
    let s = Source::new();
    assert!(s.init());
    push(&s, &with_count(0, 0, 2));
    assert!(s.shutdown());
    assert!(!s.initialized.get());
    assert_eq!(r.dm.unregistered.get(), 1);
    assert_eq!(r.om.released.get(), 1);
    assert!(s.stations.borrow().is_empty());
    assert!(s.city.borrow().is_none());
    assert!(s.ms2.borrow().is_none());
    assert!(r.w.subscriptions(&s).is_empty());
}

/// Behaviour: after shutdown the bus no longer reaches the source. Why: the six notifications are removed.
#[test]
fn bus_messages_do_not_reach_a_shut_down_source() {
    let r = rig();
    let s = Source::new();
    assert!(s.init());
    assert!(s.shutdown());
    r.w.send(MSG_DISPATCH_END, Msg::new().data(1, u64::from(DISPATCH_TYPE)).data(2, 7));
    assert!(r.dm.asked.borrow().is_empty());
}

/// Behaviour: shutting down a source that never started does nothing. Why: the original returns early while its init flag is clear.
#[test]
fn shutdown_before_init_is_a_no_op() {
    let r = rig();
    let s = Source::new();
    assert!(s.shutdown());
    assert_eq!(r.dm.unregistered.get(), 0);
    assert_eq!(r.om.released.get(), 0);
}

/// Behaviour: a source can be started again after shutdown. Why: shutdown clears the init flag and the handles, so the next init takes them again and registers again.
#[test]
fn init_after_shutdown_registers_again() {
    let r = rig();
    let s = Source::new();
    assert!(s.init());
    assert!(s.shutdown());
    assert!(s.init());
    assert_eq!(r.dm.registered.get(), 2);
    assert_eq!(r.w.subscriptions(&s), SUBSCRIBED.to_vec());
}
