//! The message bus of a [`World`](crate::World): a framework message server wrapped in a recorder.
//! It is registered in the service table and added to the framework's tick list during app setup.
//! After phase 2 this is the typed bus.

use std::cell::RefCell;
use std::rc::Rc;

use framework::Object;
use framework::message2::{
    MessageId, MessageRef, MessageServer2, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};
use framework::object::InterfaceId;

/// The payload of a message sent through the facade: the four data slots, the string and the
/// `Object` slot of StandardMessage, by number (the message ID is the caller's).
#[derive(Clone, Default)]
pub struct Msg {
    data: [Option<u64>; 4],
    string: Option<String>,
    unknown: Option<Rc<dyn Object>>,
}

impl Msg {
    pub fn new() -> Msg {
        Msg::default()
    }
    /// `SetData``n` (n = 1..4).
    pub fn data(mut self, n: usize, v: u64) -> Msg {
        assert!((1..=4).contains(&n), "cRZMessage2Standard has data slots 1..4, not {n}");
        self.data[n - 1] = Some(v);
        self
    }
    /// `SetString`.
    pub fn string(mut self, s: &str) -> Msg {
        self.string = Some(s.to_string());
        self
    }
    /// `SetUnknown` (`SetVoid1` of the original's senders).
    pub fn unknown(mut self, obj: Rc<dyn Object>) -> Msg {
        self.unknown = Some(obj);
        self
    }

    /// The StandardMessage of type `id` with this payload, for a test that calls the server
    /// itself (`w.ms2().message_post(&Msg::new().message(id), true)`).
    pub fn message(&self, id: u32) -> MessageRef {
        self.build(id)
    }

    pub(crate) fn build(&self, id: u32) -> MessageRef {
        let m = StandardMessage::with_type(id);
        for (i, d) in self.data.iter().enumerate() {
            if let Some(v) = d {
                framework::message2::Message2::set_data(&*m, i + 1, *v);
            }
        }
        if let Some(s) = &self.string {
            framework::message2::Message2::set_string(&*m, Some(s.clone()));
        }
        if let Some(u) = &self.unknown {
            framework::message2::Message2::set_unknown(&*m, Some(u.clone()));
        }
        m
    }
}

/// One message that went through the bus: `MessageSend` (`posted == false`) or `MessagePost`.
#[derive(Clone)]
pub struct Sent {
    pub id: u32,
    pub posted: bool,
    msg: MessageRef,
}

impl Sent {
    /// `GetData``n` (n = 1..4).
    pub fn data(&self, n: usize) -> u64 {
        self.msg.get_data(n)
    }
    /// `GetString`.
    pub fn string(&self) -> Option<String> {
        self.msg.get_string()
    }
    /// The object slot as `I`, when the sender recorded it as that interface (what
    /// `framework::message2::take_unknown` reads).
    pub fn unknown<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self) -> Option<Rc<I>> {
        framework::message2::take_unknown::<I>(&*self.msg)
    }
    /// The message as the catalog type `M` (its data), when its type is `M::ID`.
    pub fn take<M: MessageId>(&self) -> Option<M::Data> {
        framework::message2::receive::<M>(&*self.msg)
    }
}

/// The optional hook a probe runs on each message.
type ProbeHook = RefCell<Option<Rc<dyn Fn(&MessageRef)>>>;

/// A message target a test subscribes (`w.probe("tag")`): it records `(tag, type)` of each
/// message it gets in the World's delivery log, then runs its hook (`on_message`), if any.
pub struct Probe {
    tag: &'static str,
    log: Rc<RefCell<Vec<(&'static str, u32)>>>,
    hook: ProbeHook,
    me: std::rc::Weak<Probe>,
}

impl Probe {
    pub(crate) fn new(tag: &'static str, log: Rc<RefCell<Vec<(&'static str, u32)>>>) -> Rc<Probe> {
        Rc::new_cyclic(|me| Probe { tag, log, hook: RefCell::new(None), me: me.clone() })
    }
    /// The probe as a MessageTarget2Interface, for Add/RemoveNotification.
    pub fn target(&self) -> TargetRef {
        self.me.upgrade().expect("the probe is alive")
    }
    /// Runs `f` on every message the probe gets, after recording it.
    pub fn on_message(&self, f: impl Fn(&MessageRef) + 'static) {
        *self.hook.borrow_mut() = Some(Rc::new(f));
    }
}

impl MessageTarget2Interface for Probe {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.log.borrow_mut().push((self.tag, msg.get_type()));
        let hook = self.hook.borrow().clone();
        if let Some(f) = hook {
            f(msg);
        }
        true
    }
}

/// The server the World installs: forwards every call to the game's MessageServer2 and records
/// what was sent or posted, in call order.
pub(crate) struct RecordingServer {
    pub(crate) inner: Rc<MessageServer2>,
    pub(crate) sent: RefCell<Vec<Sent>>,
}

impl RecordingServer {
    /// `new MessageServer2` + `SetAlwaysClearQueueOnTick(false)`, as Application's service setup does.
    pub(crate) fn new() -> Rc<RecordingServer> {
        let inner = MessageServer2::new();
        inner.set_always_clear_queue_on_tick(false);
        Rc::new(RecordingServer { inner, sent: RefCell::new(Vec::new()) })
    }

    fn record(&self, msg: &MessageRef, posted: bool) {
        self.sent.borrow_mut().push(Sent { id: msg.get_type(), posted, msg: msg.clone() });
    }

    /// The message types `target` is subscribed to (the server's notification map), ascending.
    /// `target` is compared by object address, so the object itself or its target face both match.
    pub(crate) fn subscriptions_of(&self, addr: *const ()) -> Vec<u32> {
        let Some((map, _, _)) = self.inner.census_notifications() else {
            panic!("the message server is dispatching: read subscriptions between calls")
        };
        let mut out: Vec<u32> = map
            .into_iter()
            .filter(|(_, targets)| targets.iter().any(|t| same_object(t, addr)))
            .map(|(ty, _)| ty)
            .collect();
        out.sort_unstable();
        out
    }
}

fn same_object(t: &TargetRef, addr: *const ()) -> bool {
    if Rc::as_ptr(t).cast::<()>() == addr {
        return true;
    }
    t.as_unknown().is_some_and(|u| Rc::as_ptr(&u).cast::<()>() == addr)
}

impl MessageServer2Interface for RecordingServer {
    fn message_send(&self, msg: &MessageRef) -> bool {
        self.record(msg, false);
        self.inner.message_send(msg)
    }
    fn message_post(&self, msg: &MessageRef, to_front: bool) -> bool {
        self.record(msg, true);
        self.inner.message_post(msg, to_front)
    }
    framework::delegate! { to self.inner;
        fn add_notification(&self, target: &TargetRef, msg_type: u32) -> bool;
        fn remove_notification(&self, target: &TargetRef, msg_type: u32) -> bool;
    }
    fn general_message_post_to_target(&self, msg: &MessageRef, target: &TargetRef) -> bool {
        self.record(msg, true);
        self.inner.general_message_post_to_target(msg, target)
    }
    framework::delegate! { to self.inner;
        fn cancel_general_message_posts_to_target(&self, target: &TargetRef) -> bool;
        fn on_tick(&self, n: u32) -> bool;
        fn get_message_queue_size(&self) -> u32;
        fn set_always_clear_queue_on_tick(&self, b: bool);
        fn census_notifications(&self) -> Option<(Vec<(u32, Vec<TargetRef>)>, u32, usize)>;
    }
}

/// The bus in the framework's tick list (MessageServer2's SystemService: 0x04fa845b,
/// priority 5000000).
pub(crate) struct BusService(pub(crate) Rc<RecordingServer>);

impl av_base::Service for BusService {
    fn service_id(&self) -> u32 {
        SID_MESSAGE_SERVER2
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        5_000_000
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _running: bool) {}
    framework::delegate! { to self.0.inner;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
    }
    fn on_tick(&self, n: u32) -> bool {
        self.0.on_tick(n)
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

/// MessageServer2's service ID (`SystemService(83526747, 5000000)`).
pub(crate) const SID_MESSAGE_SERVER2: u32 = 0x04fa_845b;
