//! How a send scales: it must copy only the targets registered for its type (and the catch-all type 0),
//! reuse a pooled snapshot vector instead of allocating one per message, and give a nested send its own.
use super::*;
use crate::complexity::{assert_linear, grows_linearly};

thread_local! {
    static STEPS: Cell<u64> = const { Cell::new(0) };
    static FRESH: Cell<u64> = const { Cell::new(0) };
}

/// Records `n` steps of building a send's target snapshot (one per list lookup, one per copied target).
pub(super) fn snapshot_steps(n: usize) {
    STEPS.with(|c| c.set(c.get() + u64::try_from(n).expect("step count")));
}

/// Records a send that found no pooled snapshot vector and started a new one.
pub(super) fn fresh_snapshot() {
    FRESH.with(|c| c.set(c.get() + 1));
}

/// A target that counts what it receives and, for one message type, sends another message from inside
/// its `do_message`.
struct Listener {
    heard: Cell<u64>,
    resend: Option<(std::rc::Weak<MessageServer2>, u32, u32)>,
}

impl MessageTarget2Interface for Listener {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.heard.set(self.heard.get() + 1);
        if let Some((server, on, send)) = &self.resend
            && msg.get_type() == *on
            && let Some(server) = server.upgrade()
        {
            server.message_send(&(StandardMessage::with_type(*send) as MessageRef));
        }
        true
    }
}

fn listener() -> Rc<Listener> {
    Rc::new(Listener { heard: Cell::new(0), resend: None })
}

fn register(server: &MessageServer2, target: &Rc<Listener>, msg_type: u32) {
    assert!(server.add_notification(&(target.clone() as TargetRef), msg_type));
}

/// Sends one message of each type in `types`, returning (snapshot steps, fresh snapshot vectors).
fn work_of_sends(server: &MessageServer2, types: impl IntoIterator<Item = u32>) -> (u64, u64) {
    STEPS.with(|c| c.set(0));
    FRESH.with(|c| c.set(0));
    for t in types {
        assert!(server.message_send(&(StandardMessage::with_type(t) as MessageRef)));
    }
    (STEPS.with(Cell::get), FRESH.with(Cell::get))
}

/// `n` listeners, each on its own type `1..=n`, plus three catch-all listeners; one message per type.
fn own_type_sends(n: u32) -> (u64, u64) {
    let server = MessageServer2::new();
    let own: Vec<_> = (1..=n).map(|t| (t, listener())).collect();
    for (t, l) in &own {
        register(&server, l, *t);
    }
    let all: Vec<_> = (0..3).map(|_| listener()).collect();
    for l in &all {
        register(&server, l, 0);
    }
    let work = work_of_sends(&server, 1..=n);
    assert!(own.iter().all(|(_, l)| l.heard.get() == 1), "each listener hears its own type once");
    assert!(all.iter().all(|l| l.heard.get() == u64::from(n)), "a catch-all listener hears every send");
    work
}

/// Behaviour: twenty times more messages, each with one listener of its own plus three catch-all listeners,
/// cost exactly twenty times the snapshot work, and every send after the first reuses the same snapshot
/// vector. Why: a send looks up its type's list and type 0's list and copies only those targets, so the
/// work per message is the number of its targets, never the size of the whole registry.
#[test]
fn sending_scales_with_the_messages_not_the_registry() {
    let (small_steps, small_fresh) = own_type_sends(100);
    let (large_steps, large_fresh) = own_type_sends(2000);
    assert_eq!(small_steps, 100 * (2 + 1 + 3), "two lookups, one own target and three catch-alls per send");
    let ratio = assert_linear("snapshot steps", 100, small_steps, 2000, large_steps);
    assert!((ratio - 20.0).abs() < 1e-9, "{small_steps} -> {large_steps}");
    assert_eq!((small_fresh, large_fresh), (1, 1), "the snapshot vector is pooled");
}

/// Behaviour: a listener that sends another message from inside `do_message` gets a second snapshot
/// vector, and the outer send still reaches every listener after it; both vectors are pooled afterwards.
/// Why: the outer snapshot is still being walked, so a nested send cannot reuse it.
#[test]
fn a_nested_send_gets_its_own_snapshot() {
    let server = MessageServer2::new();
    let inner = listener();
    let resender = Rc::new(Listener { heard: Cell::new(0), resend: Some((Rc::downgrade(&server), 1, 2)) });
    let after = listener();
    register(&server, &resender, 1);
    register(&server, &after, 1);
    register(&server, &inner, 2);
    assert_eq!(work_of_sends(&server, [1]).1, 2);
    assert_eq!((resender.heard.get(), after.heard.get(), inner.heard.get()), (1, 1, 1));
    assert_eq!(work_of_sends(&server, [1, 1]).1, 0, "both vectors came back to the pool");
    assert_eq!((resender.heard.get(), after.heard.get(), inner.heard.get()), (3, 3, 3));
}

/// Behaviour (negative control): when every listener is a catch-all, each send copies all of them, and the
/// snapshot-step count sees the quadratic growth. Why: a guardrail that cannot fail proves nothing.
#[test]
fn send_guardrail_rejects_a_copy_of_every_listener_per_message() {
    let catch_all = |n: u32| {
        let server = MessageServer2::new();
        let all: Vec<_> = (0..n).map(|_| listener()).collect();
        for l in &all {
            register(&server, l, 0);
        }
        work_of_sends(&server, 1..=n).0
    };
    let (small, large) = (catch_all(100), catch_all(2000));
    assert!(!grows_linearly(100, small, 2000, large), "{small} -> {large}");
}
