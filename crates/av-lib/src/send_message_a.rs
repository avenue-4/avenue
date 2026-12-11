//! fn:SendMessageA: port of the original game module (sheet R1-O0-11).

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::{PersistResourceKey, Serializable};
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

/// Creates a message of the given type, sets its group and instance from the key as data 1 and data 2 (both zero-extended to 64 bits), and attaches the data as the extra payload only when it is present.
/// The message is built with the standard message type, which is always available, so there is no failure path to handle. The message server is the shared framework service, and it is used without a null check.
/// The message is posted without the immediate-dispatch flag, and the local reference is then released.
pub fn send_message_a(msg_type: u32, key: &PersistResourceKey, extra_data: Option<&Rc<dyn Serializable>>) {
    let msg = StandardMessage::new();
    msg.set_type(msg_type);
    msg.set_data(1, u64::from(key.group_id));
    msg.set_data(2, u64::from(key.instance_id));
    if let Some(d) = extra_data {
        // Sets flag bit 0x20 on the message and keeps a reference to the extra payload.
        msg.set_has_bits(0x20);
        *msg.extra.borrow_mut() = Some(d.clone() as Rc<dyn framework::Object>);
    }
    let msg: MessageRef = msg;
    message_server2().message_post(&msg, false);
}

/// `GetFramework()->GetSystemService(0x4fa845b, 0x652294c7)`: `SL::spMS2` of the av_iface.
fn message_server2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}
