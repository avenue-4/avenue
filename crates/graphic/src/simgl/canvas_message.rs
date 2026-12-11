//! The messages the canvas posts: window events, mouse events and key events.
//! Message types and IIDs are the constants used by their constructors and the interface lookup implementations.
//! The objects live in an `Rc` (built by `new()`; see docs/ARCHITECTURE.md "COM in the port"): receivers get the message as a `&dyn Message2` and query it, so no `Rc` reaches them.
//! So the interface lookup hands out typed faces: a receiver holding the message as a base `Message2` reference queries it for `dyn MouseMessageInterface` and calls its methods.

use std::cell::Cell;
use std::rc::Rc;

use framework::Object;
use framework::message::{Message2, MessageType};

/// `Message2` interface ID, as the three interface lookup implementations compare it.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZMESSAGE2: u32 = -1524460364i32 as u32;

/// CanvasMessage ctor: type 0x1A10630A in the upper half of f8.
pub const MSG_TYPE_CANVAS: u32 = 0x1A10630A;
/// MouseMessage ctor: type 0xFA0C6390.
pub const MSG_TYPE_MOUSE: u32 = 0xFA0C6390;
/// KeyMessage ctor: type 0x7A104750.
pub const MSG_TYPE_KEY: u32 = 0x7A104750;

/// `CanvasMessageInterface` interface ID, compared by the canvas message's the interface lookup.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZCANVASMESSAGE: u32 = -636460294i32 as u32;
/// `MouseMessageInterface` interface ID, compared by the mouse message's the interface lookup.
pub const IID_IGZMOUSEMESSAGE: u32 = 437018975;
/// `KeyMessageInterface` interface ID, compared by the key message's the interface lookup.
pub const IID_IGZKEYMESSAGE: u32 = 437274434;

/// `CanvasMessageInterface` interface: its methods follow the `Message2` methods.
/// Slots 3..7 (Create, `GetType`, `SetType`, operator==, operator<) are the port's [`Message2`].
pub trait CanvasMessageInterface: Message2 {
    /// Initializes the message with the given canvas event.
    fn initialize(&self, event: u32);
    /// Returns the event type of this message.
    fn event_type(&self) -> i32;
}

/// `MouseMessageInterface` interface: its methods follow the `Message2` methods.
pub trait MouseMessageInterface: Message2 {
    /// Initializes the message with the mouse event, position, key flags and wheel delta.
    fn initialize(&self, event: u32, position: (i32, i32), key_flags: u32, wheel_delta: i32);
    /// Returns the event type of this message.
    fn event_type(&self) -> i32;
    /// Returns the mouse position as an (x, y) pair.
    fn position(&self) -> (i32, i32);
    /// Returns the wheel delta.
    fn wheel_delta(&self) -> i32;
    /// Returns the key flags.
    fn key_flags(&self) -> u32;
}

/// `KeyMessageInterface` interface: its methods follow the `Message2` methods.
pub trait KeyMessageInterface: Message2 {
    /// Initializes the message with the key event, key code, key flags and repeat count.
    fn initialize(&self, event: u32, key: u32, key_flags: u32, repeat_count: u32);
    /// Returns the event type of this message.
    fn event_type(&self) -> i32;
    /// Returns the key code.
    fn key(&self) -> u32;
    /// Returns the key flags.
    fn key_flags(&self) -> u32;
    /// Returns the repeat count.
    fn repeat_count(&self) -> u32;
}

framework::interface_id!(
    dyn CanvasMessageInterface = IID_IGZCANVASMESSAGE;
    dyn MouseMessageInterface = IID_IGZMOUSEMESSAGE;
    dyn KeyMessageInterface = IID_IGZKEYMESSAGE;
);

macro_rules! message_common {
    ($t:ident, $face:path) => {
        impl Object for $t {
            // Interface lookup: Message2, Object,
            // then the message's own interface (tools/sc4skel.py --faces).
            // The port's message trait is the stand-in `framework::message::Message2`,
            // asked through IID_IGZMESSAGE2 above; the real
            // `message2::Message2` has no interface lookup to reach these faces from.
            framework::interfaces! { $t {
                dyn Message2,
                dyn Object,
                dyn $face,
            } }
        }

        /// The Message2 slots: GetType/SetType on the type word; the
        /// canvas messages carry no data slots.
        impl Message2 for $t {
            fn get_type(&self) -> MessageType {
                self.msg_type.get()
            }
            fn set_type(&mut self, msg_type: MessageType) {
                self.msg_type.set(msg_type);
            }
            fn get_data1(&self) -> u64 {
                0
            }
            fn get_data2(&self) -> u64 {
                0
            }
            fn get_data3(&self) -> u64 {
                0
            }
            fn set_data1(&mut self, _data: u64) {}
            fn set_data2(&mut self, _data: u64) {}
            fn set_data3(&mut self, _data: u64) {}
        }
    };
}

/// CanvasMessage: a canvas event (see `canvas::canvas_msg`).
pub struct CanvasMessage {
    msg_type: Cell<u32>,
    /// f10, -1 until Initialize.
    event: Cell<i32>,
}

impl CanvasMessage {
    /// Creates a canvas message with type `0x1A10630A` and event `-1`.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { msg_type: Cell::new(MSG_TYPE_CANVAS), event: Cell::new(-1) })
    }
}

impl CanvasMessageInterface for CanvasMessage {
    fn initialize(&self, event: u32) {
        self.event.set(event.cast_signed());
    }
    fn event_type(&self) -> i32 {
        self.event.get()
    }
}

message_common!(CanvasMessage, CanvasMessageInterface);

/// MouseMessage: event, position, key flags and wheel delta.
pub struct MouseMessage {
    msg_type: Cell<u32>,
    /// f10.
    event: Cell<i32>,
    /// f14/f18.
    position: Cell<(i32, i32)>,
    /// f1c.
    wheel_delta: Cell<i32>,
    /// f20.
    key_flags: Cell<u32>,
}

impl MouseMessage {
    /// Creates a mouse message with type `0xFA0C6390`.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new(Self {
            msg_type: Cell::new(MSG_TYPE_MOUSE),
            event: Cell::new(-1),
            position: Cell::new((0, 0)),
            wheel_delta: Cell::new(0),
            key_flags: Cell::new(0),
        });
        // A receiver holding the message as a plain message finds the mouse interface again.
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn MouseMessageInterface>));
        rc
    }
}

impl MouseMessageInterface for MouseMessage {
    fn initialize(&self, event: u32, position: (i32, i32), key_flags: u32, wheel_delta: i32) {
        self.event.set(event.cast_signed());
        self.position.set(position);
        self.wheel_delta.set(wheel_delta);
        self.key_flags.set(key_flags);
    }
    fn event_type(&self) -> i32 {
        self.event.get()
    }
    fn position(&self) -> (i32, i32) {
        self.position.get()
    }
    fn wheel_delta(&self) -> i32 {
        self.wheel_delta.get()
    }
    fn key_flags(&self) -> u32 {
        self.key_flags.get()
    }
}

message_common!(MouseMessage, MouseMessageInterface);

/// KeyMessage: event, key, key flags, repeat count.
pub struct KeyMessage {
    msg_type: Cell<u32>,
    /// f10.
    event: Cell<i32>,
    /// f14, f18, f1c.
    key: Cell<u32>,
    key_flags: Cell<u32>,
    repeat_count: Cell<u32>,
}

impl KeyMessage {
    /// Creates a key message with type `0x7A104750`.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            msg_type: Cell::new(MSG_TYPE_KEY),
            event: Cell::new(-1),
            key: Cell::new(0),
            key_flags: Cell::new(0),
            repeat_count: Cell::new(0),
        })
    }
}

impl KeyMessageInterface for KeyMessage {
    fn initialize(&self, event: u32, key: u32, key_flags: u32, repeat_count: u32) {
        self.event.set(event.cast_signed());
        self.key.set(key);
        self.key_flags.set(key_flags);
        self.repeat_count.set(repeat_count);
    }
    fn event_type(&self) -> i32 {
        self.event.get()
    }
    fn key(&self) -> u32 {
        self.key.get()
    }
    fn key_flags(&self) -> u32 {
        self.key_flags.get()
    }
    fn repeat_count(&self) -> u32 {
        self.repeat_count.get()
    }
}

message_common!(KeyMessage, KeyMessageInterface);

#[cfg(test)]
mod tests;
