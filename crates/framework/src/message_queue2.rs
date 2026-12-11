//! A queue of messages, and the manager that keeps message queues keyed by ID.
//! The game's director registers the manager, but does not add it as a system service.
//! Unlike the original game, the objects are `Rc` (not `Send`), so the lock every method takes cannot be contended and is left out. The queue's thread signal stays: pushes signal it and the blocking getters wait on it. The list is a `VecDeque` (same order) and the map a `BTreeMap`
//! (same key order).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::Object;
use crate::cast::*;
use crate::message2::{Message2, MessageRef};
use crate::threading::ThreadSignal;

/// The queue answers queries for the message-queue interface ID.
pub const IID_IGZMESSAGEQUEUE2: u32 = 0xa52294cd;
/// The manager answers queries for the message-queue-manager interface ID.
pub const IID_IGZMESSAGEQUEUEMANAGER2: u32 = 0x652294bc;
/// The system-service interface query is answered by the embedded system-service base.
pub const IID_IGZSYSTEMSERVICE: u32 = 0x287fb697;
/// The manager's constructor initialises its system-service base with the arguments 1694139444 and 5000000.
pub const SERVICE_ID_MESSAGE_QUEUE_MANAGER2: u32 = 0x64fa8434;
pub const SERVICE_PRIORITY_MESSAGE_QUEUE_MANAGER2: i32 = 5_000_000;
/// TimedWait(1000000) of `GetFrontMessageBlock` / `GetBackMessageBlock` (µs).
const BLOCK_WAIT_US: u32 = 1_000_000;

/// Methods of the message-queue interface, one per vtable slot (26 slots).
pub trait MessageQueue2Interface {
    fn push_back(&self, msg: Option<MessageRef>);
    fn push_front(&self, msg: Option<MessageRef>);
    fn remove_first_found(&self, msg: &dyn Message2) -> bool;
    fn remove_last_found(&self, msg: &dyn Message2) -> bool;
    fn remove_all_found(&self, msg: &dyn Message2) -> i32;
    fn remove_first_found_type(&self, t: u32) -> bool;
    fn remove_last_found_type(&self, t: u32) -> bool;
    fn remove_all_found_type(&self, t: u32) -> i32;
    fn remove_all(&self) -> i32;
    fn peek_front_type(&self) -> u32;
    fn peek_back_type(&self) -> u32;
    fn peek_anywhere_type(&self, t: u32) -> bool;
    fn peek_front_message(&self) -> Option<MessageRef>;
    fn peek_back_message(&self) -> Option<MessageRef>;
    fn peek_anywhere_message(&self, msg: &dyn Message2) -> Option<MessageRef>;
    fn get_front_message(&self) -> Option<MessageRef>;
    fn get_back_message(&self) -> Option<MessageRef>;
    fn get_front_message_block(&self) -> MessageRef;
    fn get_back_message_block(&self) -> MessageRef;
    fn get_message_count(&self) -> i32;
    fn get_anywhere_message(&self, msg: &dyn Message2) -> Option<MessageRef>;
}
crate::interface_id!(dyn MessageQueue2Interface = IID_IGZMESSAGEQUEUE2);

pub type QueueRef = Rc<dyn MessageQueue2Interface>;

/// A queue of messages, stored as a list of optional message references, with a thread signal.
pub struct MessageQueue2 {
    /// The list of messages (front = the end node's `next`).
    list: RefCell<VecDeque<Option<MessageRef>>>,
    signal: ThreadSignal,
    // The reference count is the `Rc`'s. Add and release have no other effect, and nothing reads the count.
}

/// The element's message comparison, here [`Message2::is_equal`].
/// A null element is dereferenced by the original (crash); the port treats it as no match.
// The queue stores `Option` slots and passes each one by reference from iterator closures.
#[allow(clippy::ref_option)]
fn elem_eq(e: &Option<MessageRef>, msg: &dyn Message2) -> bool {
    e.as_ref().is_some_and(|m| m.is_equal(msg))
}

/// The element's type, a null element crashes the original, here type 0.
// Used as `map_or(0, elem_type)` on `&Option` slots, so the reference stays.
#[allow(clippy::ref_option)]
fn elem_type(e: &Option<MessageRef>) -> u32 {
    e.as_ref().map_or(0, |m| m.get_type())
}

impl MessageQueue2 {
    /// Starts with an empty list and a thread signal initialised to 0.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { list: RefCell::new(VecDeque::new()), signal: ThreadSignal::new(false) })
    }

    /// Pops the front (`f10`) element, as `GetFrontMessage` does after the peek.
    fn pop(&self, front: bool) -> Option<MessageRef> {
        let mut l = self.list.borrow_mut();
        if l.is_empty() {
            return None;
        }
        // The original AddRefs the element it hands out (`(*v6)->f8`): a null element crashes it.
        let e = if front { l.pop_front() } else { l.pop_back() };
        Some(e.flatten().expect("null message in the queue (the original crashes)"))
    }
}

impl Object for MessageQueue2 {
    // Answers the message-queue interface ID and the base-unknown ID (1), adding a reference to the result.
    crate::interfaces! { MessageQueue2 {
        dyn crate::Object,
        dyn crate::message_queue2::MessageQueue2Interface,
    } }
}

impl MessageQueue2Interface for MessageQueue2 {
    /// Appends a message at the back. Signals waiters if the queue was empty before the push.
    fn push_back(&self, msg: Option<MessageRef>) {
        let mut l = self.list.borrow_mut();
        let was = l.len();
        l.push_back(msg);
        drop(l);
        if was == 0 {
            self.signal.signal();
        }
    }
    /// Prepends a message at the front. Signals waiters if the queue was empty before the push.
    fn push_front(&self, msg: Option<MessageRef>) {
        let mut l = self.list.borrow_mut();
        let was = l.len();
        l.push_front(msg);
        drop(l);
        if was == 0 {
            self.signal.signal();
        }
    }
    /// Erases the first message equal to `msg`, searching from the front.
    fn remove_first_found(&self, msg: &dyn Message2) -> bool {
        let mut l = self.list.borrow_mut();
        match l.iter().position(|e| elem_eq(e, msg)) {
            Some(i) => {
                l.remove(i);
                true
            }
            None => false,
        }
    }
    /// Erases the last message equal to `msg`, searching from the back.
    fn remove_last_found(&self, msg: &dyn Message2) -> bool {
        let mut l = self.list.borrow_mut();
        match l.iter().rposition(|e| elem_eq(e, msg)) {
            Some(i) => {
                l.remove(i);
                true
            }
            None => false,
        }
    }
    /// Erases every message equal to `msg` and returns how many were removed.
    fn remove_all_found(&self, msg: &dyn Message2) -> i32 {
        let mut l = self.list.borrow_mut();
        let before = l.len();
        l.retain(|e| !elem_eq(e, msg));
        (before - l.len()).trunc::<i32>()
    }
    /// Erases the first message of type `t`, searching from the front.
    fn remove_first_found_type(&self, t: u32) -> bool {
        let mut l = self.list.borrow_mut();
        match l.iter().position(|e| elem_type(e) == t) {
            Some(i) => {
                l.remove(i);
                true
            }
            None => false,
        }
    }
    /// Erases the last message of type `t`, searching from the back.
    fn remove_last_found_type(&self, t: u32) -> bool {
        let mut l = self.list.borrow_mut();
        match l.iter().rposition(|e| elem_type(e) == t) {
            Some(i) => {
                l.remove(i);
                true
            }
            None => false,
        }
    }
    /// Erases every message of type `t` and returns how many were removed.
    fn remove_all_found_type(&self, t: u32) -> i32 {
        let mut l = self.list.borrow_mut();
        let before = l.len();
        l.retain(|e| elem_type(e) != t);
        (before - l.len()).trunc::<i32>()
    }
    /// Clears the queue and returns the number of messages it held.
    fn remove_all(&self) -> i32 {
        let old = std::mem::take(&mut *self.list.borrow_mut());
        let n = old.len().trunc::<i32>();
        drop(old);
        n
    }
    /// Returns the type of the front message, or 0 if the queue is empty.
    fn peek_front_type(&self) -> u32 {
        self.list.borrow().front().map_or(0, elem_type)
    }
    /// Returns the type of the back message, or 0 if the queue is empty.
    fn peek_back_type(&self) -> u32 {
        self.list.borrow().back().map_or(0, elem_type)
    }
    /// Returns whether any message of type `t` is in the queue.
    fn peek_anywhere_type(&self, t: u32) -> bool {
        self.list.borrow().iter().any(|e| elem_type(e) == t)
    }
    /// Returns the front message with an added reference, leaving it in the queue.
    fn peek_front_message(&self) -> Option<MessageRef> {
        let l = self.list.borrow();
        if l.is_empty() {
            return None;
        }
        Some(l.front().cloned().flatten().expect("null message (the original crashes)"))
    }
    /// Returns the back message with an added reference, leaving it in the queue.
    fn peek_back_message(&self) -> Option<MessageRef> {
        let l = self.list.borrow();
        if l.is_empty() {
            return None;
        }
        Some(l.back().cloned().flatten().expect("null message (the original crashes)"))
    }
    /// Returns the first message equal to `msg`, searching from the front, without removing it.
    fn peek_anywhere_message(&self, msg: &dyn Message2) -> Option<MessageRef> {
        self.list.borrow().iter().find(|e| elem_eq(e, msg)).cloned().flatten()
    }
    /// Removes and returns the front message.
    fn get_front_message(&self) -> Option<MessageRef> {
        self.pop(true)
    }
    /// Removes and returns the back message.
    fn get_back_message(&self) -> Option<MessageRef> {
        self.pop(false)
    }
    /// Removes and returns the front message. While the queue is empty it waits on the thread signal with a timed wait of 1000000 between checks, and always returns a message.
    /// On an empty queue this only returns once another thread pushes a message. Here the queue lives on the game thread (its list is a `RefCell` inside an `Rc`, not shared across threads), so nothing can fill it during the wait and an empty queue blocks forever. Because the port uses `Rc` and `&self` objects rather than cross-thread COM objects, callers on the game thread must check `get_message_count` first.
    fn get_front_message_block(&self) -> MessageRef {
        loop {
            if let Some(m) = self.get_front_message() {
                return m;
            }
            self.signal.timed_wait(BLOCK_WAIT_US);
        }
    }
    /// Removes and returns the back message, waiting as [`get_front_message_block`](Self::get_front_message_block) does.
    /// The same caveat applies: on the game thread an empty queue never fills, so it blocks forever.
    fn get_back_message_block(&self) -> MessageRef {
        loop {
            if let Some(m) = self.get_back_message() {
                return m;
            }
            self.signal.timed_wait(BLOCK_WAIT_US);
        }
    }
    /// Returns the number of messages in the queue.
    fn get_message_count(&self) -> i32 {
        self.list.borrow().len().trunc::<i32>()
    }
    /// Removes and returns the first message equal to `msg`, searching from the front.
    fn get_anywhere_message(&self, msg: &dyn Message2) -> Option<MessageRef> {
        let mut l = self.list.borrow_mut();
        let i = l.iter().position(|e| elem_eq(e, msg))?;
        l.remove(i).flatten()
    }
}
// Dropping the queue tears down its thread signal and drops its messages.

/// Message-queue-manager interface, with 14 methods.
pub trait MessageQueueManager2Interface {
    fn get_queue(&self, id: u32) -> Option<QueueRef>;
    fn add_queue(&self, id: u32) -> bool;
    fn add_queue_with(&self, id: u32, queue: Option<QueueRef>) -> bool;
    fn remove_queue(&self, id: u32) -> bool;
    fn remove_queue_ptr(&self, queue: Option<&QueueRef>) -> bool;
    fn remove_all_queues(&self) -> bool;
    fn get_queue_count(&self) -> i32;
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
}
crate::interface_id!(dyn MessageQueueManager2Interface = IID_IGZMESSAGEQUEUEMANAGER2);

/// A manager that holds the message queues, keyed by ID, behind a lock-free cell.
pub struct MessageQueueManager2 {
    /// The system service that the manager is registered with (ID 0x64fa8434, timeout 5000000).
    pub service: crate::system_service::SystemService,
    /// The map of message queues, keyed by ID.
    queues: RefCell<BTreeMap<u32, Option<QueueRef>>>,
}

impl MessageQueueManager2 {
    /// Creates a manager with an empty map of queues and a system-service base initialised with 1694139444 and 5000000. The COM factory allocates a new manager the same way.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            service: crate::system_service::SystemService::new(
                SERVICE_ID_MESSAGE_QUEUE_MANAGER2,
                SERVICE_PRIORITY_MESSAGE_QUEUE_MANAGER2,
            ),
            queues: RefCell::new(BTreeMap::new()),
        })
    }
}

impl Object for MessageQueueManager2 {
    // Answers the manager interface ID with this object. The system-service ID and ID 1 are answered by the embedded system-service base.
    // The system-service face is not an `Rc<dyn>` trait, because its methods take `&mut self`. It is exposed as the object viewed as the base-unknown interface under that ID, read via `query_aliased`.
    crate::interfaces! { MessageQueueManager2 {
        dyn crate::message_queue2::MessageQueueManager2Interface,
        id crate::message_queue2::IID_IGZSYSTEMSERVICE => |o| crate::answer!(dyn Object, Rc::clone(o)),
        dyn crate::Object,
    } }
    // Reference counting on this face forwards to the system-service base's count. The `Rc` handles it instead, with no last-release action and no reader of the count.
}

impl MessageQueueManager2Interface for MessageQueueManager2 {
    /// Looks up the queue for this ID in the map and reference-counts the found entry before returning it. A null entry would fault at this point.
    fn get_queue(&self, id: u32) -> Option<QueueRef> {
        let q = self.queues.borrow();
        let e = q.get(&id)?;
        Some(e.clone().expect("AddRef on a null queue (the original crashes)"))
    }
    /// Returns false if the ID is already taken. Otherwise creates a new queue, inserts it into the map under this ID, and returns true.
    fn add_queue(&self, id: u32) -> bool {
        if self.queues.borrow().contains_key(&id) {
            return false;
        }
        let q: QueueRef = MessageQueue2::new();
        self.queues.borrow_mut().insert(id, Some(q));
        true
    }
    /// Returns false if the ID is already taken. Otherwise inserts the given queue under this ID; a null queue is stored as-is.
    fn add_queue_with(&self, id: u32, queue: Option<QueueRef>) -> bool {
        if self.queues.borrow().contains_key(&id) {
            return false;
        }
        self.queues.borrow_mut().insert(id, queue);
        true
    }
    /// Removes the entry with this key from the map.
    fn remove_queue(&self, id: u32) -> bool {
        let old = self.queues.borrow_mut().remove(&id);
        old.is_some()
    }
    /// Removes the first entry, in key order, whose stored queue pointer equals the given one. A null argument matches a null entry.
    fn remove_queue_ptr(&self, queue: Option<&QueueRef>) -> bool {
        let addr = |q: Option<&QueueRef>| q.map_or(std::ptr::null(), |q| Rc::as_ptr(q).cast::<()>());
        let want = addr(queue);
        let key = self.queues.borrow().iter().find(|(_, v)| addr(v.as_ref()) == want).map(|(k, _)| *k);
        match key {
            Some(k) => {
                let old = self.queues.borrow_mut().remove(&k);
                drop(old);
                true
            }
            None => false,
        }
    }
    /// Destroys every entry, leaving the map empty. Returns true.
    fn remove_all_queues(&self) -> bool {
        let old = std::mem::take(&mut *self.queues.borrow_mut());
        drop(old);
        true
    }
    /// Returns the number of entries in the map.
    fn get_queue_count(&self) -> i32 {
        self.queues.borrow().len().trunc::<i32>()
    }
    /// Always returns true.
    fn init(&self) -> bool {
        true
    }
    /// Always returns true.
    fn shutdown(&self) -> bool {
        true
    }
}
// Drops the map, the critical section and the base system service, in that order.
