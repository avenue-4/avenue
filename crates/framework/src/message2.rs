//! The message server the game uses for app, UI and simulation messages, with the message, target and server types. It replaces the older `crate::message` module, which the graphic crate still uses; new code uses this module.
//! Messages, targets and the server are shared `Rc`s, and their methods take `&self`, because a target may be called from inside a dispatch it started. State therefore lives in `Cell`/`RefCell`. Pointers stored in a message (`SetVoid1`, `SetUnknown`) are a `u64` handle, with the object kept, and an `Rc<dyn Object>` here.

use crate::collections::HashMap;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::Object;
use crate::cast::*;

mod typed;
use crate::thread_state::THREAD_STATE;
pub use typed::{AsMessage2, MessageServer2Ext, Subscriptions};

/// Interface id under which `Message2` is queried.
pub const IID_IGZMESSAGE2: u32 = 0xa52294b4;
/// Interface id under which `Message2StandardInterface` is queried.
pub const IID_IGZMESSAGE2STANDARD: u32 = 0x65297976;
/// The message target interface: the subobject every target answers (e.g. the app object's
/// subobject).
pub const IID_IGZMESSAGETARGET2: u32 = 0x452294aa;
/// MessageServer2Interface (SysServPtr<MessageServer2Interface, 1696765127, 83526747>).
pub const IID_IGZMESSAGESERVER2: u32 = 0x652294c7;
/// Registered as a system service with arguments `83526747` and `5000000` when the server is constructed.
pub const SERVICE_ID_MESSAGE_SERVER2: u32 = 0x04fa845b;
pub const SERVICE_PRIORITY_MESSAGE_SERVER2: i32 = 5_000_000;
/// Class id under which the game's COM director registers the message server.
pub const CLSID_GZMESSAGESERVER2: u32 = 0x252294e9;
pub const CLSID_GZMESSAGEQUEUEMANAGER2: u32 = 0x452294df;
pub const CLSID_RZMESSAGE2STANDARD: u32 = 0x46df45e7;

/// The `Message2` and `Message2StandardInterface` methods, one per interface slot (39 in total).
pub trait Message2: Any {
    fn get_type(&self) -> u32;
    fn set_type(&self, t: u32);
    /// Accessors for data slot 1: has-data, data, void, set-data and set-void.
    /// The same five accessors apply to slots 2, 3 and 4. `n` is 1..=4.
    fn get_has_data(&self, n: usize) -> bool;
    fn get_data(&self, n: usize) -> u64;
    fn set_data(&self, n: usize, v: u64);
    fn get_string(&self) -> Option<String>;
    fn set_string(&self, s: Option<String>);
    /// Returns the `Object` attached to the message, if any. The default is a message with no `Object` slot, which answers None; the canvas key and mouse messages do this.
    fn get_unknown(&self) -> Option<Rc<dyn Object>> {
        None
    }
    /// Attaches an `Object` to the message. The default has no slot and keeps nothing.
    fn set_unknown(&self, u: Option<Rc<dyn Object>>) {
        let _ = u;
    }
    /// Stores an object in slot `n` (1..=4) as a typed pointer. The object is kept with the message and its address goes in the slot. The default (a message with no object store) keeps only the address.
    fn set_void_object(&self, n: usize, o: Option<Rc<dyn Object>>) {
        let address = o.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64);
        self.set_data(n, address);
    }
    /// Returns the object stored in slot `n` by [`set_void_object`], typed; None when that slot holds no object.
    /// [`set_void_object`]: `Message2::set_void_object`
    fn get_void_object(&self, n: usize) -> Option<Rc<dyn Object>> {
        let _ = n;
        None
    }
    /// Two messages are equal when their types are equal.
    fn is_equal(&self, other: &dyn Message2) -> bool {
        self.get_type() == other.get_type()
    }
    /// The interface lookup for the faces a derived message adds (the command dispatcher message's
    /// command face, IID 0x4b99446a; the canvas key and mouse messages' key and mouse faces): the
    /// object as a [`DynObj`](crate::DynObj), read with `.role::<dyn IFoo>()`. The standard message
    /// itself adds none (its three IIDs are the message itself).
    fn query_message_face(&self, _iid: u32) -> Option<crate::DynObj> {
        None
    }
}

/// The plain-data part of [`StandardMessage`], changed under one borrow.
#[derive(Default)]
struct MsgPlain {
    has: u8,
    msg_type: u32,
    data: [u64; 4],
    string: Option<String>,
}

/// `StandardMessage`: the standard message. It holds a reference count, has-flags, a type, data
/// and void slots 1 to 4, a string, an `Object` and an extra slot.
pub struct StandardMessage {
    /// One bit per slot, set when that slot's data or void setter is called (see the port for the
    /// bits).
    st: RefCell<MsgPlain>,
    /// An `Object` pointer.
    pub unknown: RefCell<Option<Rc<dyn Object>>>,
    /// The extra object, held as its `Object` face.
    pub extra: RefCell<Option<Rc<dyn Object>>>,
    /// The objects the `SetVoidN` pointers of slots 1..4 point at ([`Message2::set_void_object`]),
    /// kept as long as the message.
    pub void_objects: RefCell<[Option<Rc<dyn Object>>; 4]>,
}

impl StandardMessage {
    /// A new message with every field zeroed.
    /// The COM factory makes the same object from the class's own 80-byte allocator.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            st: RefCell::new(MsgPlain::default()),
            unknown: RefCell::new(None),
            extra: RefCell::new(None),
            void_objects: RefCell::new([None, None, None, None]),
        })
    }
    /// The has-flags byte (bit layout: see `HAS_STRING`, `HAS_UNKNOWN` and the per-slot bits).
    pub fn has(&self) -> u8 {
        self.st.borrow().has
    }
    /// Sets the given bits in the has-flags byte.
    pub fn set_has_bits(&self, bits: u8) {
        self.st.borrow_mut().has |= bits;
    }
    /// The usual pattern `new; SetType(t)`.
    pub fn with_type(t: u32) -> Rc<Self> {
        let m = Self::new();
        m.set_type(t);
        m
    }
}

/// Flag bits in the flags byte: data slot N uses bit `0x02 << (N-1)`, the string uses `0x40` and the `Object` uses `0x80`.
const HAS_STRING: u8 = 0x40;
const HAS_UNKNOWN: u8 = 0x80;

impl crate::Object for StandardMessage {
    // The IIDs `0xa52294b4`, `1` and `0x65297976` all return this object, with a reference added.
    crate::interfaces! { StandardMessage {
        dyn Message2,
        dyn crate::Object,
        dyn Message2StandardInterface,
    } }
    // Reference counting is left to `Rc`; releasing the last reference runs no extra action.
}

impl Message2 for StandardMessage {
    /// Returns the message's type id.
    fn get_type(&self) -> u32 {
        self.st.borrow().msg_type
    }
    /// Sets the message's type id.
    fn set_type(&self, t: u32) {
        self.st.borrow_mut().msg_type = t;
    }
    fn get_has_data(&self, n: usize) -> bool {
        self.st.borrow().has & (0x02u8 << (n - 1)) != 0
    }
    /// The data and void getters for slot N read the same slot (0x18 + 8 * (N - 1)).
    fn get_data(&self, n: usize) -> u64 {
        self.st.borrow().data[n - 1]
    }
    /// Stores the value in data slot `n` and sets that slot's presence bit in the flags.
    fn set_data(&self, n: usize, v: u64) {
        let mut st = self.st.borrow_mut();
        st.data[n - 1] = v;
        st.has |= 0x02u8 << (n - 1);
    }
    /// Stores the object with the message, with its address in slot `n`.
    fn set_void_object(&self, n: usize, o: Option<Rc<dyn Object>>) {
        let address = o.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64);
        // The payload is always readable back as the plain handle it was stored as.
        if let Some(o) = &o {
            crate::concrete_slot::publish_role(o);
        }
        let old = std::mem::replace(&mut self.void_objects.borrow_mut()[n - 1], o);
        self.set_data(n, address);
        drop(old);
    }
    /// Returns the kept object for slot `n`, provided the slot still holds the address it was stored with.
    fn get_void_object(&self, n: usize) -> Option<Rc<dyn Object>> {
        let o = self.void_objects.borrow()[n - 1].clone()?;
        let stored = self.st.borrow().data[n - 1];
        (Rc::as_ptr(&o).cast::<()>() as u64 == stored).then_some(o)
    }
    fn get_string(&self) -> Option<String> {
        self.st.borrow().string.clone()
    }
    /// Sets the string. The string flag is set when a string is given.
    fn set_string(&self, s: Option<String>) {
        let mut st = self.st.borrow_mut();
        st.has = if s.is_some() { st.has | HAS_STRING } else { st.has & !HAS_STRING };
        let old = std::mem::replace(&mut st.string, s);
        drop(st);
        drop(old);
    }
    /// Returns the attached `Object`, or None if none is set.
    fn get_unknown(&self) -> Option<Rc<dyn Object>> {
        self.unknown.borrow().clone()
    }
    /// Replaces the attached `Object`; the old one is dropped. The flag follows whether one is given.
    fn set_unknown(&self, u: Option<Rc<dyn Object>>) {
        {
            let mut st = self.st.borrow_mut();
            st.has = if u.is_some() { st.has | HAS_UNKNOWN } else { st.has & !HAS_UNKNOWN };
        }
        // The payload is always readable back as the plain handle it was stored as.
        if let Some(u) = &u {
            crate::concrete_slot::publish_role(u);
        }
        let old = std::mem::replace(&mut *self.unknown.borrow_mut(), u);
        drop(old);
    }
}

impl Message2StandardInterface for StandardMessage {}

pub type MessageRef = Rc<dyn Message2>;

/// Message2StandardInterface (IID 0x65297976): its slots are on [`Message2`] in the port, so the
/// face only marks the objects that answer it.
pub trait Message2StandardInterface: Message2 {}

crate::interface_id!(dyn Message2 = IID_IGZMESSAGE2; dyn Message2StandardInterface = IID_IGZMESSAGE2STANDARD);

/// A typed message (docs/ARCHITECTURE.md "Type-safe seams", P1): the message type `ID` and how its
/// data sits in the StandardMessage slots, so sender and receiver agree at compile time.
/// Most are declared with [`message!`](crate::message).
pub trait MessageId {
    const ID: u32;
    type Data;
    /// Writes `data` into the message's slots.
    fn put(payload: &Self::Data, msg: &dyn Message2);
    /// Reads the data back (None when a required slot is missing).
    fn take(msg: &dyn Message2) -> Option<Self::Data>;
}

/// Builds a new message of type `M::ID` carrying the given data.
pub fn make<M: MessageId>(payload: &M::Data) -> MessageRef {
    let m = StandardMessage::with_type(M::ID);
    M::put(payload, &*m);
    m
}

/// Returns the data of `msg` if its type is `M::ID`, otherwise None.
pub fn receive<M: MessageId>(msg: &dyn Message2) -> Option<M::Data> {
    if msg.get_type() != M::ID {
        return None;
    }
    M::take(msg)
}

/// Sends a typed message through the server.
pub fn send<M: MessageId>(server: &dyn MessageServer2Interface, payload: &M::Data) -> bool {
    server.message_send(&make::<M>(payload))
}

/// Posts a typed message through the server; `flag` is passed on.
pub fn post<M: MessageId>(server: &dyn MessageServer2Interface, payload: &M::Data, to_front: bool) -> bool {
    server.message_post(&make::<M>(payload), to_front)
}

/// A value that fits a StandardMessage data slot (SetDataN(unsigned long) / `GetDataN`).
pub trait MessageSlot: Sized {
    fn to_slot(&self) -> u64;
    fn from_slot(v: u64) -> Self;
}

macro_rules! message_slot_int {
    ($($t:ty),*) => {$(
        impl MessageSlot for $t {
            // Generic over every integer width: `as` is the only conversion common to them all.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_possible_wrap,
                clippy::cast_lossless,
                clippy::cast_sign_loss
            )]
            fn to_slot(&self) -> u64 {
                *self as u64
            }
            // Generic over every integer width: `as` is the only conversion common to them all.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_possible_wrap,
                clippy::cast_lossless,
                clippy::cast_sign_loss
            )]
            fn from_slot(v: u64) -> Self {
                v as $t
            }
        }
    )*};
}
message_slot_int!(u8, u16, u32, u64, i8, i16, i32, i64, usize, isize);

impl MessageSlot for bool {
    fn to_slot(&self) -> u64 {
        u64::from(*self)
    }
    fn from_slot(v: u64) -> Self {
        v != 0
    }
}

/// `message!(pub OccupantInserted = 0x99ef1142 { unknown: dyn OccupantInterface });` declares the
/// message as a struct that is also its own `Data`. Each field travels in one slot of the
/// `StandardMessage`: `data1`..`data4` (any [`MessageSlot`]; `SetVoidN` writes the same slot as
/// `SetDataN`, so a pointer is a `u64` there), `unknown` (the `Object` slot, `Option<Rc<dyn I>>`, I
/// an [`Interface`](crate::object::InterfaceId) over `Object`) or `string` (the string slot, `SetString`
/// / `GetString`, `Option<String>` from a declared `String`). A field is
/// named after its slot, or named apart with `name @ slot`, which keeps the slot stated:
///
/// ```ignore
/// message!(pub CityPostInit = 0x26d31ec1 { city @ unknown: dyn ISC4City });
/// message!(pub ExemplarChanged = 0xc53d10aa { group @ data1: u32, instance @ data2: u32 });
/// ```
///
/// `put` sets the typed `Object` slot and the legacy `Rc<Rc<dyn I>>` unmigrated receivers
/// downcast to; `take` queries the typed slot for `dyn I`, then reads a legacy sender's
/// `Rc<Rc<dyn I>>`.
#[macro_export]
macro_rules! message {
    ($(#[$m:meta])* $vis:vis $name:ident = $id:tt $(;)?) => {
        $crate::message!($(#[$m])* $vis $name = $id {});
    };
    ($(#[$m:meta])* $vis:vis $name:ident = $id:tt { $($f:ident $(@ $slot:ident)? : $t:ty),* $(,)? } $(;)?) => {
        $(#[$m])*
        #[derive(Clone, Default)]
        $vis struct $name {
            $(pub $f: $crate::message!(@ty [$($slot)? $f] $t),)*
        }
        impl $crate::message2::MessageId for $name {
            const ID: u32 = $id;
            type Data = $name;
            #[allow(unused_variables)]
            fn put(payload: &Self::Data, msg: &dyn $crate::message2::Message2) {
                $($crate::message!(@put [$($slot)? $f] $f $t, payload, msg);)*
            }
            #[allow(unused_variables)]
            fn take(msg: &dyn $crate::message2::Message2) -> ::core::option::Option<Self::Data> {
                ::core::option::Option::Some($name { $($f: $crate::message!(@take [$($slot)? $f] $t, msg),)* })
            }
        }
    };
    // `[slot name]` when the field says `name @ slot`, `[name]` when the name is the slot: the
    // first ident is the slot either way.
    (@ty [unknown $($_n:ident)?] $t:ty) => { ::core::option::Option<::std::rc::Rc<$t>> };
    (@ty [void1 $($_n:ident)?] $t:ty) => { ::core::option::Option<::std::rc::Rc<$t>> };
    (@ty [void2 $($_n:ident)?] $t:ty) => { ::core::option::Option<::std::rc::Rc<$t>> };
    (@ty [void3 $($_n:ident)?] $t:ty) => { ::core::option::Option<::std::rc::Rc<$t>> };
    (@ty [void4 $($_n:ident)?] $t:ty) => { ::core::option::Option<::std::rc::Rc<$t>> };
    (@ty [string $($_n:ident)?] $t:ty) => { ::core::option::Option<$t> };
    (@ty [$s:ident $($_n:ident)?] $t:ty) => { $t };
    (@put [unknown $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => {
        match &$d.$f {
            ::core::option::Option::Some(u) => {
                $crate::concrete_slot::publish_role::<$t>(u);
                let typed: ::std::rc::Rc<dyn $crate::object::Object> = u.clone();
                $m.set_unknown(::core::option::Option::Some(typed));
            }
            ::core::option::Option::None => $m.set_unknown(::core::option::Option::None),
        }
    };
    // The string setter sets the string flag only when a string is given.
    (@put [string $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => {
        $m.set_string(::core::clone::Clone::clone(&$d.$f).map(::std::string::String::from))
    };
    (@put [void1 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $crate::message!(@put_void 1, $f, $d, $m) };
    (@put [void2 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $crate::message!(@put_void 2, $f, $d, $m) };
    (@put [void3 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $crate::message!(@put_void 3, $f, $d, $m) };
    (@put [void4 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $crate::message!(@put_void 4, $f, $d, $m) };
    (@put_void $n:literal, $f:ident, $d:ident, $m:ident) => {
        $m.set_void_object($n, $d.$f.clone().map(|o| {
            $crate::concrete_slot::publish_role(&o);
            let o: ::std::rc::Rc<dyn $crate::object::Object> = o;
            o
        }))
    };
    (@put [data1 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $m.set_data(1, $crate::message2::MessageSlot::to_slot(&$d.$f)) };
    (@put [data2 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $m.set_data(2, $crate::message2::MessageSlot::to_slot(&$d.$f)) };
    (@put [data3 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $m.set_data(3, $crate::message2::MessageSlot::to_slot(&$d.$f)) };
    (@put [data4 $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => { $m.set_data(4, $crate::message2::MessageSlot::to_slot(&$d.$f)) };
    (@put [$s:ident $($_n:ident)?] $f:ident $t:ty, $d:ident, $m:ident) => {
        ::core::compile_error!(concat!("message!: `", stringify!($s), "` is not a slot (data1..data4, void1..void4, unknown, string)"))
    };
    (@take [unknown $($_n:ident)?] $t:ty, $m:ident) => {
        $crate::message2::take_unknown::<$t>($m)
    };
    (@take [string $($_n:ident)?] $t:ty, $m:ident) => { $m.get_string().map(<$t>::from) };
    (@take [void1 $($_n:ident)?] $t:ty, $m:ident) => { $crate::message2::take_void_object::<$t>($m, 1) };
    (@take [void2 $($_n:ident)?] $t:ty, $m:ident) => { $crate::message2::take_void_object::<$t>($m, 2) };
    (@take [void3 $($_n:ident)?] $t:ty, $m:ident) => { $crate::message2::take_void_object::<$t>($m, 3) };
    (@take [void4 $($_n:ident)?] $t:ty, $m:ident) => { $crate::message2::take_void_object::<$t>($m, 4) };
    (@take [data1 $($_n:ident)?] $t:ty, $m:ident) => { <$t as $crate::message2::MessageSlot>::from_slot($m.get_data(1)) };
    (@take [data2 $($_n:ident)?] $t:ty, $m:ident) => { <$t as $crate::message2::MessageSlot>::from_slot($m.get_data(2)) };
    (@take [data3 $($_n:ident)?] $t:ty, $m:ident) => { <$t as $crate::message2::MessageSlot>::from_slot($m.get_data(3)) };
    (@take [data4 $($_n:ident)?] $t:ty, $m:ident) => { <$t as $crate::message2::MessageSlot>::from_slot($m.get_data(4)) };
    (@take [$s:ident $($_n:ident)?] $t:ty, $m:ident) => { ::core::default::Default::default() };
}

/// The object slot of `msg` as `dyn I`: the sender recorded it as that interface when it put it in
/// the message ([`publish_role`](crate::concrete_slot::publish_role), which `message!` does).
pub fn take_unknown<I: crate::object::InterfaceId + crate::concrete_slot::Role + ?Sized>(
    msg: &dyn Message2,
) -> Option<Rc<I>> {
    let u = msg.get_unknown()?;
    crate::concrete_slot::role_of::<I, _>(&u)
}

/// The object of `SetVoidN` slot `n` of `msg` as `dyn I`, when the sender kept one
/// ([`Message2::set_void_object`]) and recorded it as that interface.
pub fn take_void_object<I: crate::object::InterfaceId + crate::concrete_slot::Role + ?Sized>(
    msg: &dyn Message2,
    n: usize,
) -> Option<Rc<I>> {
    let u = msg.get_void_object(n)?;
    crate::concrete_slot::role_of::<I, _>(&u)
}

/// `MessageTarget2Interface`: the message target trait; `do_message` handles a message.
pub trait MessageTarget2Interface {
    fn do_message(&self, msg: &MessageRef) -> bool;
    /// The target's `Object` face, for targets that are COM objects. Such implementers return `Some(self)`, since the trait has no supertrait. The default (None) is a target that is not a COM object.
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn crate::Object>> {
        None
    }
    /// This exists only in Avenue. It is read-only: the Rust type behind this target (the class the
    /// original's RTTI would name), for the registry census of crates/av-test/src/census.rs (sc4kit
    /// registry-census). Overridden only by a port type that stands for several original classes
    /// (av_networks `UndergroundConnectionOccupantCom`); nothing in the game reads it.
    fn census_type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
}
crate::interface_id!(dyn MessageTarget2Interface = IID_IGZMESSAGETARGET2);

pub type TargetRef = Rc<dyn MessageTarget2Interface>;

/// Registry census of a message server: notification map, lock and delayed-change count.
pub type NotificationCensus = (Vec<(u32, Vec<TargetRef>)>, u32, usize);

/// MessageServer2Interface, slot by slot.
pub trait MessageServer2Interface {
    fn message_send(&self, msg: &MessageRef) -> bool;
    fn message_post(&self, msg: &MessageRef, to_front: bool) -> bool;
    fn add_notification(&self, target: &TargetRef, msg_type: u32) -> bool;
    fn remove_notification(&self, target: &TargetRef, msg_type: u32) -> bool;
    fn general_message_post_to_target(&self, msg: &MessageRef, target: &TargetRef) -> bool;
    fn cancel_general_message_posts_to_target(&self, target: &TargetRef) -> bool;
    fn on_tick(&self, n: u32) -> bool;
    fn get_message_queue_size(&self) -> u32;
    fn set_always_clear_queue_on_tick(&self, b: bool);
    /// This exists only in Avenue, and is read-only: the notification map as (type, targets in list
    /// order), the lock (`notification_lock`) and the number of delayed changes, for the registry
    /// census of crates/av-test/src/census.rs (sc4kit registry-census). None: not a
    /// `MessageServer2`, or the map is borrowed right now.
    fn census_notifications(&self) -> Option<NotificationCensus> {
        None
    }
}
crate::interface_id!(dyn MessageServer2Interface = IID_IGZMESSAGESERVER2);

/// One node of the delayed list: `add` is true for an add (1) or false for a remove (0), `target`
/// is the target (held with its own reference), and the notification type is kept as well.
struct DelayedAddOrRemove {
    add: bool,
    target: TargetRef,
    msg_type: u32,
}

/// A 16-byte entry in the general post deque: the target and the message, both referenced by the entry.
struct GeneralMessageTargetInfo {
    target: TargetRef,
    msg: MessageRef,
}

/// The plain counters of [`MessageServer2`].
struct ServerCounters {
    /// The number of messages `on_tick` took from the queue.
    messages_delivered: u64,
    /// 1 in the constructor; `set_always_clear_queue_on_tick` writes it.
    always_clear_queue_on_tick: bool,
    /// Non-zero while the map is read (`message_send`) or changed (`add_notification` /
    /// `remove_notification`); a change asked for meanwhile goes to `delayed`.
    notification_lock: u32,
    /// The countdown for sending general messages, kept between calls.
    general_countdown: i32,
}

impl Default for ServerCounters {
    fn default() -> Self {
        Self { messages_delivered: 0, always_clear_queue_on_tick: true, notification_lock: 0, general_countdown: 0 }
    }
}

/// The message server. It is single-threaded, shared through `Rc`, with state in `Cell`/`RefCell`, so it has no critical sections. There is no thread signal, since nothing blocks on the queue.
pub struct MessageServer2 {
    /// The system service, created with the arguments 83526747 and 5000000.
    pub service_id: Cell<u32>,
    pub service_running: Cell<bool>,
    /// Pending messages, held in a deque. Messages can be pushed at either end, and reading the front message removes it.
    queue: RefCell<VecDeque<MessageRef>>,
    /// The number of messages `on_tick` took from the queue (u64, `incq`).
    /// The counters and flags, all plain data (`messages_delivered`, `always_clear_queue_on_tick`,
    /// `notification_lock`, `general_countdown`); see [`ServerCounters`].
    st: RefCell<ServerCounters>,
    /// A list of `DelayedAddOrRemove`.
    delayed: RefCell<VecDeque<DelayedAddOrRemove>>,
    /// A map from message type (u32) to a pointer to a list of targets (load factor 1.0). Only
    /// find/insert/erase by type, never iterated, so the bucket order of libc++ does not show; the
    /// lists keep their order and are never empty (an empty one is deleted and erased).
    notifications: RefCell<HashMap<u32, Vec<TargetRef>>>,
    /// A queue of `GeneralMessageTargetInfo`.
    general: RefCell<VecDeque<GeneralMessageTargetInfo>>,
    /// Re-entrant scratch pool for `message_send` target snapshots, avoiding a fresh heap allocation per message.
    target_scratch: RefCell<Vec<Vec<TargetRef>>>,
}

impl MessageServer2 {
    /// A new server starts with empty containers, cleared counters and flags, and one state value set to 1.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            service_id: Cell::new(SERVICE_ID_MESSAGE_SERVER2),
            service_running: Cell::new(false),
            queue: RefCell::new(VecDeque::new()),
            st: RefCell::new(ServerCounters::default()),
            delayed: RefCell::new(VecDeque::new()),
            notifications: RefCell::new(HashMap::default()),
            general: RefCell::new(VecDeque::new()),
            target_scratch: RefCell::new(Vec::new()),
        })
    }
    /// Registration with the framework's tick is done by the game-side wrapper, since this crate cannot reach it. These return the result the framework call gives when it succeeds.
    pub fn init(&self) -> bool {
        true
    }
    pub fn shutdown(&self) -> bool {
        true
    }

    /// Applies all queued notification changes at once, in order, then empties the queue. This runs at the start of a send.
    /// An addition appends the target unless the message type already has it. A removal takes out every matching entry and drops the type's list once it is empty.
    fn apply_delayed_immediately(&self) {
        if self.delayed.borrow().is_empty() {
            return;
        }
        // The original walks the list in place and clears it at the end; the
        // removals here cannot release a target's last reference (the delayed
        // node still holds one), so nothing runs before the clear either way.
        let delayed = std::mem::take(&mut *self.delayed.borrow_mut());
        {
            let mut map = self.notifications.borrow_mut();
            for d in &delayed {
                if d.add {
                    let list = map.entry(d.msg_type).or_default();
                    if !list.iter().any(|t| Rc::ptr_eq(t, &d.target)) {
                        list.push(d.target.clone());
                    }
                } else if let Some(list) = map.get_mut(&d.msg_type)
                    && list.iter().any(|t| Rc::ptr_eq(t, &d.target))
                {
                    list.retain(|t| !Rc::ptr_eq(t, &d.target));
                    if list.is_empty() {
                        map.remove(&d.msg_type);
                    }
                }
            }
        }
        drop(delayed);
    }

    /// Called at the end of each direct add or remove of a notification. Unless already replaying (see the guard above) or the server's flag is set, it replays the queued changes from the front through the add or remove, popping each one after it is applied.
    fn do_delayed_notification_additions_and_removals(&self) {
        if THREAD_STATE.with(|tls| tls.already_here.get()) {
            return;
        }
        THREAD_STATE.with(|tls| tls.already_here.set(true));
        if self.st.borrow().notification_lock == 0 {
            loop {
                let front = self.delayed.borrow().front().map(|d| (d.add, d.target.clone(), d.msg_type));
                let Some((add, target, msg_type)) = front else { break };
                if add {
                    self.add_notification(&target, msg_type);
                } else {
                    self.remove_notification(&target, msg_type);
                }
                let popped = self.delayed.borrow_mut().pop_front();
                drop(popped);
            }
        }
        THREAD_STATE.with(|tls| tls.already_here.set(false));
    }

    /// Delivers general posts, called from the tick. It delivers as many as the queue held when the countdown started. A call that finds the countdown at 0 or below loads it with the queue length minus one; a nested call from a message handler with the countdown above 0 continues it.
    /// Each turn takes the front entry if there is one and calls the target's message handler, ignoring the result. It then re-reads and decrements the countdown, so messages posted during delivery wait for the next tick unless cancelled entries freed room.
    fn send_general_messages(&self) {
        // The entry being delivered is held until the next one replaces it, and until the call ends.
        let mut held: Option<GeneralMessageTargetInfo> = None;
        let mut countdown = self.st.borrow().general_countdown;
        if countdown > 0 {
            countdown -= 1;
            self.st.borrow_mut().general_countdown = countdown;
        } else {
            // `movl 0x128(%rbx), %eax`: the low 32 bits of the size.
            let size = (self.general.borrow().len().trunc::<u32>()).cast_signed();
            countdown = size.wrapping_sub(1);
            self.st.borrow_mut().general_countdown = countdown;
            if size <= 0 {
                return;
            }
        }
        loop {
            let next = self.general.borrow_mut().pop_front();
            if let Some(entry) = next {
                let info = held.insert(entry);
                info.target.do_message(&info.msg);
                countdown = self.st.borrow().general_countdown;
            }
            let more = countdown > 0;
            countdown = countdown.wrapping_sub(1);
            self.st.borrow_mut().general_countdown = countdown;
            if !more {
                break;
            }
        }
        // Dropping a `GeneralMessageTargetInfo` drops the message (`msg`) first, then the target.
        if let Some(info) = held {
            drop(info.msg);
            drop(info.target);
        }
    }
}

impl MessageServer2Interface for MessageServer2 {
    /// This exists only in Avenue. It is a census accessor (see the trait): a read of the map, the
    /// lock and the delayed list.
    fn census_notifications(&self) -> Option<NotificationCensus> {
        let map = self.notifications.try_borrow().ok()?;
        let delayed = self.delayed.try_borrow().map(|d| d.len()).ok()?;
        // order-free: sorted by the unique message type right below
        let mut v: Vec<(u32, Vec<TargetRef>)> = map.iter().map(|(t, l)| (*t, l.clone())).collect();
        v.sort_by_key(|(t, _)| *t);
        let lock = self.st.borrow().notification_lock;
        Some((v, lock, delayed))
    }
    /// Applies the delayed changes first. Then, with the dispatch-in-progress flag raised, it copies into a vector (taking a reference to each) the targets registered for this message's exact type, followed by those registered for type 0, in list order. It lowers the flag and calls `DoMessage` on each copied target, ignoring the result. A target in both lists receives the message twice. Changes made from inside a `DoMessage` apply to the map immediately, since the flag is already lowered, and so they miss this dispatch because the vector is fixed.
    fn message_send(&self, msg: &MessageRef) -> bool {
        self.apply_delayed_immediately();
        self.st.borrow_mut().notification_lock += 1;
        let det = crate::clock::deterministic();
        let mut targets: Vec<TargetRef> = if det {
            Vec::new()
        } else {
            self.target_scratch.borrow_mut().pop().unwrap_or_else(|| {
                #[cfg(test)]
                tests_send_scaling::fresh_snapshot();
                Vec::new()
            })
        };
        let mut msg_type = msg.get_type();
        if det {
            loop {
                if let Some(list) = self.notifications.borrow().get(&msg_type) {
                    targets.extend(list.iter().cloned());
                }
                if msg_type == 0 {
                    break;
                }
                msg_type = 0;
            }
        } else {
            let _bookkeeping = crate::clock::begin_presentation();
            let notifications = self.notifications.borrow();
            loop {
                #[cfg(test)]
                tests_send_scaling::snapshot_steps(1);
                if let Some(list) = notifications.get(&msg_type) {
                    #[cfg(test)]
                    tests_send_scaling::snapshot_steps(list.len());
                    targets.extend(list.iter().cloned());
                }
                if msg_type == 0 {
                    break;
                }
                msg_type = 0;
            }
        }
        {
            let mut st = self.st.borrow_mut();
            st.notification_lock = st.notification_lock.saturating_sub(1);
        }
        for target in &targets {
            target.do_message(msg);
        }
        // ~vector (libc++ __vector_base) releases from the back.
        while let Some(target) = targets.pop() {
            drop(target);
        }
        if !det {
            let _bookkeeping = crate::clock::begin_presentation();
            if targets.capacity() <= 4096 {
                let mut pool = self.target_scratch.borrow_mut();
                if pool.len() < 16 {
                    pool.push(targets);
                }
            }
        }
        true
    }

    /// Posts the message to the front of the queue when `flag` is set, otherwise to the back. The queue keeps a reference to the message.
    fn message_post(&self, msg: &MessageRef, to_front: bool) -> bool {
        let mut queue = self.queue.borrow_mut();
        if to_front {
            queue.push_front(msg.clone());
        } else {
            queue.push_back(msg.clone());
        }
        true
    }

    /// Registers `target` for `msg_type`. If no dispatch is in progress, it raises the in-progress flag, appends the target to the type's list (creating the list on first use) unless it is already there, lowers the flag, and then applies the queued delayed changes. Otherwise it queues the addition as a delayed change.
    fn add_notification(&self, target: &TargetRef, msg_type: u32) -> bool {
        if self.st.borrow().notification_lock == 0 {
            self.st.borrow_mut().notification_lock = 1;
            {
                let mut map = self.notifications.borrow_mut();
                let list = map.entry(msg_type).or_default();
                if !list.iter().any(|t| Rc::ptr_eq(t, target)) {
                    list.push(target.clone());
                }
            }
            {
                let mut st = self.st.borrow_mut();
                st.notification_lock = st.notification_lock.saturating_sub(1);
            }
            self.do_delayed_notification_additions_and_removals();
        } else {
            self.delayed.borrow_mut().push_back(DelayedAddOrRemove { add: true, target: target.clone(), msg_type });
        }
        true
    }

    /// Unregisters `target` for `msg_type`. If no dispatch is in progress, it raises the in-progress flag, erases the first entry for the target from the type's list, and removes the type entirely if its list becomes empty. It then lowers the flag and applies the queued delayed changes. Otherwise it queues the removal as a delayed change.
    fn remove_notification(&self, target: &TargetRef, msg_type: u32) -> bool {
        if self.st.borrow().notification_lock == 0 {
            self.st.borrow_mut().notification_lock = 1;
            {
                let mut map = self.notifications.borrow_mut();
                if let Some(list) = map.get_mut(&msg_type)
                    && let Some(pos) = list.iter().position(|t| Rc::ptr_eq(t, target))
                {
                    list.remove(pos);
                    if list.is_empty() {
                        map.remove(&msg_type);
                    }
                }
            }
            {
                let mut st = self.st.borrow_mut();
                st.notification_lock = st.notification_lock.saturating_sub(1);
            }
            self.do_delayed_notification_additions_and_removals();
        } else {
            self.delayed.borrow_mut().push_back(DelayedAddOrRemove { add: false, target: target.clone(), msg_type });
        }
        true
    }

    /// Appends `(target, message)` to the general deque. Always returns false, because no caller can already hold the lock, so the unlock's recursion count is 0.
    fn general_message_post_to_target(&self, msg: &MessageRef, target: &TargetRef) -> bool {
        self.general.borrow_mut().push_back(GeneralMessageTargetInfo { target: target.clone(), msg: msg.clone() });
        false
    }

    /// Walks the general deque and removes every entry whose target matches, keeping the existing iteration behaviour. When the erased position is in the front half of the deque, the gap is closed from the front and the saved next iterator is correct. In the back half, the tail shifts left instead, so the saved next iterator skips the entry that moved into the gap, which therefore stays queued.
    /// If the last entry is erased, the iterator would run past the end of the deque. This code stops the walk at that point rather than continuing. Always returns false. The removed entries are dropped after the walk finishes.
    fn cancel_general_message_posts_to_target(&self, target: &TargetRef) -> bool {
        let mut removed = Vec::new();
        {
            let mut general = self.general.borrow_mut();
            let mut i = 0;
            while i < general.len() {
                if !Rc::ptr_eq(&general[i].target, target) {
                    i += 1;
                    continue;
                }
                let from_front = i <= (general.len() - 1) / 2;
                removed.extend(general.remove(i));
                if !from_front {
                    i += 1;
                }
            }
        }
        drop(removed);
        false
    }

    /// Delivers queued messages from the front. `n` is the queue size at entry and the counter starts at the current delivery position. Each message is passed to `MessageSend` as it is taken, advancing the counter. Without always-clear, it stops once the counter reaches the start plus `n`, so exactly `n` messages are delivered. Messages posted to the front during the tick count toward that limit, and messages posted to the back wait for the next tick.
    /// Then, if the general deque is not empty, it sends the general messages.
    fn on_tick(&self, _n: u32) -> bool {
        let count = self.queue.borrow().len().trunc::<u32>();
        let start = self.st.borrow().messages_delivered;
        let stop = start.wrapping_add(u64::from(count));
        let mut next = self.queue.borrow_mut().pop_front();
        while let Some(msg) = next.take() {
            {
                let mut st = self.st.borrow_mut();
                st.messages_delivered = st.messages_delivered.wrapping_add(1);
            }
            self.message_send(&msg);
            drop(msg);
            let (always_clear, delivered) = {
                let st = self.st.borrow();
                (st.always_clear_queue_on_tick, st.messages_delivered)
            };
            if !always_clear && delivered >= stop {
                break;
            }
            next = self.queue.borrow_mut().pop_front();
        }
        let has_general = !self.general.borrow().is_empty();
        if has_general {
            self.send_general_messages();
        }
        true
    }

    /// Returns the number of messages currently in the queue.
    fn get_message_queue_size(&self) -> u32 {
        self.queue.borrow().len().trunc::<u32>()
    }

    /// Sets whether the queue is cleared on each tick.
    fn set_always_clear_queue_on_tick(&self, b: bool) {
        self.st.borrow_mut().always_clear_queue_on_tick = b;
    }
}

#[cfg(test)]
mod typed_tests;

#[cfg(test)]
mod tests_send_scaling;
