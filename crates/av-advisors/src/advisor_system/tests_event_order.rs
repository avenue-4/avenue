//! Event delivery goes to subscribers in creation (subscription) order, never in allocator-address
//! order, and a subscriber dropped without a shutdown is skipped instead of aborting the delivery.
use super::*;
use av_testkit::api::FakeAdvisorInterface;
use std::cell::RefCell;

/// An advisor that records its tag into a shared log whenever it receives an event.
struct Recorder {
    tag: i32,
    log: Rc<RefCell<Vec<i32>>>,
}
impl Object for Recorder {}
impl FakeAdvisorInterface for Recorder {
    fn push_event(&self, _id: i32, _subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.log.borrow_mut().push(self.tag);
        true
    }
}

fn recorder(tag: i32, log: &Rc<RefCell<Vec<i32>>>) -> Rc<dyn AdvisorInterface> {
    Rc::new(Recorder { tag, log: log.clone() })
}

/// Subscribes in creation order while the addresses are made to come out in the opposite order.
#[test]
fn events_follow_creation_order_not_address_order() {
    let sys = AdvisorSystem::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let advisors: Vec<Rc<dyn AdvisorInterface>> = (0..16).map(|i| recorder(i, &log)).collect();
    // Subscribe in descending address order so the creation order can differ from address order.
    let mut by_addr: Vec<&Rc<dyn AdvisorInterface>> = advisors.iter().collect();
    by_addr.sort_by_key(|a| std::cmp::Reverse(advisor_key(a)));
    for a in &by_addr {
        sys.subscribe_to_event(7, Some(a));
    }
    sys.push_event(7, None);
    let expected: Vec<i32> =
        by_addr.iter().map(|a| advisors.iter().position(|b| Rc::ptr_eq(a, b)).unwrap() as i32).collect();
    assert_eq!(*log.borrow(), expected);
    // Delivery is repeatable.
    log.borrow_mut().clear();
    sys.push_event(7, None);
    assert_eq!(*log.borrow(), expected);
}

/// Subscribing twice keeps the first position; unsubscribing removes only that advisor.
#[test]
fn resubscribe_keeps_position_and_unsubscribe_removes() {
    let sys = AdvisorSystem::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let (a, b, c) = (recorder(1, &log), recorder(2, &log), recorder(3, &log));
    for x in [&a, &b, &c, &a] {
        sys.subscribe_to_event(1, Some(x));
    }
    sys.push_event(1, None);
    assert_eq!(*log.borrow(), vec![1, 2, 3]);
    assert!(sys.unsubscribe_from_event(1, Some(&b)));
    assert!(!sys.unsubscribe_from_event(1, Some(&b)));
    log.borrow_mut().clear();
    sys.push_event(1, None);
    assert_eq!(*log.borrow(), vec![1, 3]);
}

/// An advisor dropped without `shutdown` must not panic later deliveries; the rest still get the event.
#[test]
fn dropped_subscriber_is_skipped() {
    let sys = AdvisorSystem::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let (a, b, c) = (recorder(1, &log), recorder(2, &log), recorder(3, &log));
    for x in [&a, &b, &c] {
        sys.subscribe_to_event(5, Some(x));
    }
    drop(b);
    assert!(sys.push_event(5, None));
    assert_eq!(*log.borrow(), vec![1, 3]);
    log.borrow_mut().clear();
    assert!(sys.push_event(5, None));
    assert_eq!(*log.borrow(), vec![1, 3]);
}
