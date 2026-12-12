//! The event API 1.3 adds for versioned interfaces between mods (hook 80): the messages that reached a mod.
//!
//! A message sent in one tick ([`crate::command::InterfaceCommand::Send`]) reaches the other mods that list the
//! interface and opted in ([`crate::Registrar::interface_handler`]) at the start of the next tick, in producer order:
//! the senders in load order, each sender's messages in the order it sent them. A message sent while handling this
//! event waits for the next tick, so two mods answering each other move one hop per tick and never recurse.
//!
//! Besides the mods' messages, a batch may hold host notices ([`InterfaceMessage::is_host_notice`]): sequence 0,
//! which no mod's message has. The only one is [`INTERFACE_USER_LEFT`]: a mod that used one of the interfaces the
//! receiver provides stopped running.

use crate::wire::wire_struct;

/// The most messages a mod has waiting; one [`InterfaceMessagesEvent`] carries them all. Past it the oldest are
/// dropped, counted in [`InterfaceMessagesEvent::dropped`], and the event asks for a resync.
pub const MAX_INTERFACE_MESSAGES: usize = 256;

/// The kind of the host notice that a user of an interface stopped running: it was disabled or unloaded, or the host
/// switched it off. Only a mod that provides the interface and opted in to it gets the notice, at the first tick
/// boundary after the user stopped, once. `from` names the user, `interface` and `major` the interface it used,
/// `sequence` is 0 and `bytes` is empty; check it with [`InterfaceMessage::is_user_left`], since an interface may
/// define a kind of the same value for its own messages. A provider then drops what it keeps for that user (its
/// rules, its subscriptions), so a user need not renew its state every tick for the provider to notice it is gone.
pub const INTERFACE_USER_LEFT: u16 = u16::MAX;

/// One message on an interface.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InterfaceMessage {
    /// The id of the mod that sent it.
    pub from: String,
    /// The interface's name and major, as the manifests list it.
    pub interface: String,
    pub major: u16,
    /// What the message is, as the interface defines it.
    pub kind: u16,
    /// The sender's count of its messages, from 1: a gap means messages of it were dropped.
    pub sequence: u64,
    pub bytes: Vec<u8>,
}

wire_struct!(InterfaceMessage { from, interface, major, kind, sequence, bytes });

impl InterfaceMessage {
    /// Whether the host sent it rather than a mod: its sequence is 0, which no mod's message has.
    #[must_use]
    pub fn is_host_notice(&self) -> bool {
        self.sequence == 0
    }

    /// Whether it is the host notice that the mod `from` stopped using the interface ([`INTERFACE_USER_LEFT`]).
    #[must_use]
    pub fn is_user_left(&self) -> bool {
        self.is_host_notice() && self.kind == INTERFACE_USER_LEFT
    }
}

/// The interface messages that reached the mod since its last batch (hook 80), at most [`MAX_INTERFACE_MESSAGES`],
/// once per tick at the start of the tick.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct InterfaceMessagesEvent {
    pub messages: Vec<InterfaceMessage>,
    /// How many messages to the mod were dropped since its last batch: its queue overflowed, or their sender stopped
    /// running before they were delivered.
    pub dropped: u32,
    /// The mod's view of an interface may be stale: messages were dropped, or a mod that provided one of its
    /// interfaces stopped running. A mod rebuilds what it derived from the messages (a provider's read model, for
    /// one).
    pub resync: bool,
}

wire_struct!(InterfaceMessagesEvent { messages, dropped, resync });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: the event encodes to exactly these bytes: the message list (count, then each message's sender,
    /// interface, major, kind, sequence and bytes), the dropped count, then the resync flag. Why: the layout is frozen
    /// for 1.x once it ships; a guest compiled against it decodes exactly this.
    #[test]
    fn interface_messages_golden_bytes() {
        let event = InterfaceMessagesEvent {
            messages: vec![InterfaceMessage {
                from: "a".to_owned(),
                interface: "x.y".to_owned(),
                major: 1,
                kind: 2,
                sequence: 3,
                bytes: vec![9],
            }],
            dropped: 4,
            resync: true,
        };
        let golden = [
            1, 0, 0, 0, // one message
            1, 0, 0, 0, b'a', // from
            3, 0, 0, 0, b'x', b'.', b'y', // interface
            1, 0, // major
            2, 0, // kind
            3, 0, 0, 0, 0, 0, 0, 0, // sequence
            1, 0, 0, 0, 9, // bytes
            4, 0, 0, 0, // dropped
            1, // resync
        ];
        assert_eq!(to_bytes(&event), golden);
        assert_eq!(from_bytes::<InterfaceMessagesEvent>(&golden), Ok(event));
        assert!(from_bytes::<InterfaceMessagesEvent>(&[0, 0, 0, 0, 0, 0, 0, 0, 2]).is_err(), "resync is a bool");
    }

    /// Behaviour: the user-left notice is an ordinary message on the wire, with kind `0xffff`, sequence 0 and no
    /// bytes, so these are its exact bytes; it is a user-left notice, while a mod's message of the same kind (its
    /// sequence counts from 1) is not a host notice at all.
    /// Why: the notice is additive: a guest built before it decodes it as a message of an unknown kind, and the
    /// value of the kind and the sequence 0 are frozen for 1.x once they ship.
    #[test]
    fn user_left_notice_golden_bytes() {
        let notice = InterfaceMessage {
            from: "u".to_owned(),
            interface: "x.y".to_owned(),
            major: 1,
            kind: INTERFACE_USER_LEFT,
            sequence: 0,
            bytes: Vec::new(),
        };
        let golden = [
            1, 0, 0, 0, b'u', // from
            3, 0, 0, 0, b'x', b'.', b'y', // interface
            1, 0, // major
            0xff, 0xff, // kind
            0, 0, 0, 0, 0, 0, 0, 0, // sequence
            0, 0, 0, 0, // no bytes
        ];
        assert_eq!(to_bytes(&notice), golden);
        assert_eq!(from_bytes::<InterfaceMessage>(&golden), Ok(notice.clone()));
        assert!(notice.is_host_notice() && notice.is_user_left());
        let spoof = InterfaceMessage { sequence: 1, ..notice };
        assert!(!spoof.is_host_notice() && !spoof.is_user_left(), "a mod's message is never the notice");
    }
}
