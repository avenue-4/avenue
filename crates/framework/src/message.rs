use crate::collections::HashMap;
use std::collections::VecDeque;

use crate::Object;

// The legacy traits below cover the same interfaces as `message2`'s, so they are queried by the same IIDs: 0xa52294b4 (message), 0x452294aa (message target) and 0x652294c7 (message server).
pub use crate::message2::{IID_IGZMESSAGE2, IID_IGZMESSAGESERVER2, IID_IGZMESSAGETARGET2};

pub type MessageType = u32;

/// Message2 — message passed through the message server.
/// The original uses a type ID (u32) and up to 3 data fields.
pub trait Message2: Object {
    fn get_type(&self) -> MessageType;
    fn set_type(&mut self, msg_type: MessageType);
    fn get_data1(&self) -> u64;
    fn get_data2(&self) -> u64;
    fn get_data3(&self) -> u64;
    fn set_data1(&mut self, value: u64);
    fn set_data2(&mut self, value: u64);
    fn set_data3(&mut self, value: u64);
}
crate::interface_id!(dyn Message2 = IID_IGZMESSAGE2);

/// StandardMessage — concrete message with type + 3 data fields.
/// Matching the original's layout exactly.
pub struct StandardMessage {
    msg_type: MessageType,
    data1: u64,
    data2: u64,
    data3: u64,
}

impl StandardMessage {
    pub fn new(msg_type: MessageType) -> Self {
        Self { msg_type, data1: 0, data2: 0, data3: 0 }
    }
}

impl Object for StandardMessage {
    // Not an original class (the port's pre-design scaffold: by-value, no `Rc` identity, wrong
    // IIDs); the real StandardMessage/MessageServer2 are in message2.rs with their faces.
    // So it has no typed the interface lookup: the trait default answers none.
}

impl Message2 for StandardMessage {
    fn get_type(&self) -> MessageType {
        self.msg_type
    }
    fn set_type(&mut self, msg_type: MessageType) {
        self.msg_type = msg_type;
    }
    fn get_data1(&self) -> u64 {
        self.data1
    }
    fn get_data2(&self) -> u64 {
        self.data2
    }
    fn get_data3(&self) -> u64 {
        self.data3
    }
    fn set_data1(&mut self, value: u64) {
        self.data1 = value;
    }
    fn set_data2(&mut self, value: u64) {
        self.data2 = value;
    }
    fn set_data3(&mut self, value: u64) {
        self.data3 = value;
    }
}

/// MessageTarget2Interface — anything that can receive messages.
/// The original dispatches via `DoMessage` and checks interest via
/// subscription to specific message type IDs.
pub trait MessageTarget2Interface: Object {
    fn do_message(&mut self, msg: &dyn Message2) -> bool;
    /// The address of the object this target represents, used as its identity when targets are kept in a list and compared for add or remove.
    /// By default the target is its own identity. A bridge that stands in for another object's target returns that object's identity instead.
    fn target_identity(&self) -> *const () {
        std::ptr::from_ref::<Self>(self).cast::<()>()
    }
    /// This target as a `message2` target, for the message server that delivers `message2` messages.
    /// The default is a target that is not a `message2` target.
    fn as_message2_target(&self) -> Option<crate::message2::TargetRef> {
        None
    }
}
crate::interface_id!(dyn MessageTarget2Interface = IID_IGZMESSAGETARGET2);

/// The pub/sub message server. Subscribers register interest in specific message types.
/// On `MessageSend`, the server dispatches to all interested targets, first by exact type, then by type 0 (catch-all).
pub struct MessageServer2 {
    /// `type_id` -> list of subscribers
    subscribers: HashMap<MessageType, Vec<Box<dyn MessageTarget2Interface>>>,
    /// Posted messages waiting to be dispatched on next tick
    message_queue: VecDeque<Box<dyn Message2>>,
    tick_count: u32,
}

impl MessageServer2 {
    pub fn new() -> Self {
        Self { subscribers: HashMap::default(), message_queue: VecDeque::new(), tick_count: 0 }
    }

    /// `MessageSend` — synchronous dispatch.
    /// Dispatches to subscribers of the exact type, then to type 0 (catch-all).
    /// This matches the original's two-pass for loop.
    pub fn message_send(&mut self, msg: &dyn Message2) -> bool {
        let msg_type = msg.get_type();

        // First pass: exact type subscribers
        if let Some(targets) = self.subscribers.get_mut(&msg_type) {
            for target in targets.iter_mut() {
                target.do_message(msg);
            }
        }

        // Second pass: catch-all subscribers (type 0), if this wasn't already type 0
        if msg_type != 0
            && let Some(targets) = self.subscribers.get_mut(&0)
        {
            for target in targets.iter_mut() {
                target.do_message(msg);
            }
        }

        true
    }

    /// `MessagePost` — asynchronous: queue for dispatch on next `OnTick`.
    pub fn message_post(&mut self, msg: Box<dyn Message2>, push_front: bool) {
        if push_front {
            self.message_queue.push_front(msg);
        } else {
            self.message_queue.push_back(msg);
        }
    }

    /// `AddNotification` — subscribe a target to a message type.
    pub fn add_notification(&mut self, target: Box<dyn MessageTarget2Interface>, msg_type: MessageType) -> bool {
        self.subscribers.entry(msg_type).or_default().push(target);
        true
    }

    /// `OnTick` — called each frame, dispatches queued messages.
    pub fn on_tick(&mut self) -> bool {
        self.tick_count += 1;
        while let Some(msg) = self.message_queue.pop_front() {
            self.message_send(msg.as_ref());
        }
        true
    }
}

impl Default for MessageServer2 {
    fn default() -> Self {
        Self::new()
    }
}

impl Object for MessageServer2 {
    // Not an original class (the port's pre-design scaffold: by-value, no `Rc` identity, wrong
    // IIDs); the real StandardMessage/MessageServer2 are in message2.rs with their faces.
    // So it has no typed the interface lookup: the trait default answers none.
}

/// Standard message type for Message2StandardInterface — used as a convenience
/// to create typed messages with the standard 3-data-field layout.
pub type Message2Standard = StandardMessage;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod iid_tests {
    use super::*;
    use crate::object::InterfaceId;

    /// The legacy traits cover the same interfaces as `message2`'s, so an interface lookup through them must ask for the IIDs that identify those interfaces: 0xa52294b4 (message), 0x452294aa (message target, the subobject every target answers) and 0x652294c7 (message server).
    /// The 0x652294f1/f4/f7 values the module previously used are not real interface IDs and must not be used.
    #[test]
    fn legacy_message_interfaces_use_the_originals_iids() {
        assert_eq!(IID_IGZMESSAGE2, 0xa52294b4);
        assert_eq!(IID_IGZMESSAGETARGET2, 0x452294aa);
        assert_eq!(IID_IGZMESSAGESERVER2, 0x652294c7);
        assert_eq!(<dyn Message2 as InterfaceId>::IID, crate::message2::IID_IGZMESSAGE2);
        assert_eq!(<dyn MessageTarget2Interface as InterfaceId>::IID, crate::message2::IID_IGZMESSAGETARGET2);
    }
}
