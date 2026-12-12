//! What a mod says to the mods it shares a versioned interface with (API 1.3, command group 22).
//!
//! An interface is declared in the manifest (`[[interfaces]] provides` / `uses`, `<name>@<major>`). A message is
//! bytes plus a kind the interface defines; the host never reads them. Messages are delivered at the next tick
//! boundary, in producer order, only to the mods that list the interface and opted in with
//! [`crate::Registrar::interface_handler`]. No mod ever calls another directly.

use crate::wire::wire_enum;

/// The most bytes one [`InterfaceCommand::Send`] may carry.
pub const MAX_INTERFACE_MESSAGE_BYTES: usize = 16 * 1024;
/// The most bytes one [`InterfaceCommand::Publish`] may carry.
pub const MAX_READ_MODEL_BYTES: usize = 60 * 1024;
/// The longest interface name, in bytes.
pub const MAX_INTERFACE_NAME_BYTES: usize = 256;
/// The most messages one mod may send in one tick; the next ones are refused with a `Quota` receipt.
pub const INTERFACE_MESSAGES_PER_TICK: u32 = 64;
/// The most message bytes one mod may send in one tick; the message that would pass it is refused with a `Quota`
/// receipt.
pub const INTERFACE_BYTES_PER_TICK: usize = 256 * 1024;

/// A message on an interface, or the interface's retained read model.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InterfaceCommand {
    /// A message to every mod that lists `interface@major` and opted in to it, the sender excepted. A mod may send on
    /// an interface it provides, or on one it uses (the reply channel). Delivered at the next tick boundary.
    Send { interface: String, major: u16, kind: u16, bytes: Vec<u8> },
    /// Replaces the provider's read model of `interface@major`, retained by the host and visible from the next tick.
    /// Only the mod that provides the interface may publish it.
    Publish { interface: String, major: u16, bytes: Vec<u8> },
}

wire_enum!(InterfaceCommand {
    0 => Send { interface, major, kind, bytes },
    1 => Publish { interface, major, bytes },
});

impl InterfaceCommand {
    /// The interface the command names, with its major.
    #[must_use]
    pub fn interface(&self) -> (&str, u16) {
        match self {
            InterfaceCommand::Send { interface, major, .. } | InterfaceCommand::Publish { interface, major, .. } => {
                (interface, *major)
            }
        }
    }

    /// Whether the host takes the command: an interface name in slot syntax (lowercase letters, digits, `_` and `.`,
    /// at most [`MAX_INTERFACE_NAME_BYTES`]) and a payload within its cap.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        let (interface, _) = self.interface();
        let name_ok = !interface.is_empty()
            && interface.len() <= MAX_INTERFACE_NAME_BYTES
            && interface.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'));
        if !name_ok {
            return Err(format!("{interface:?} is not an interface name"));
        }
        let (length, cap) = match self {
            InterfaceCommand::Send { bytes, .. } => (bytes.len(), MAX_INTERFACE_MESSAGE_BYTES),
            InterfaceCommand::Publish { bytes, .. } => (bytes.len(), MAX_READ_MODEL_BYTES),
        };
        if length > cap {
            return Err(format!("a payload of {length} bytes is over the {cap} byte cap"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, command_tag};
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: the interface group's wire bytes are pinned: group tag 22, then the variant tag and its fields in
    /// declaration order. Why: guests compiled against the SDK encode these bytes; a change would break them.
    #[test]
    fn interface_command_golden_bytes() {
        assert_eq!(command_tag::INTERFACE, 22);
        let send = Command::Interface(InterfaceCommand::Send {
            interface: "x.y".to_owned(),
            major: 1,
            kind: 2,
            bytes: vec![9],
        });
        let golden = [22, 0, 3, 0, 0, 0, b'x', b'.', b'y', 1, 0, 2, 0, 1, 0, 0, 0, 9];
        assert_eq!(to_bytes(&send), golden);
        assert_eq!(from_bytes::<Command>(&golden), Ok(send));
        let publish =
            Command::Interface(InterfaceCommand::Publish { interface: "x.y".to_owned(), major: 1, bytes: vec![9] });
        let golden = [22, 1, 3, 0, 0, 0, b'x', b'.', b'y', 1, 0, 1, 0, 0, 0, 9];
        assert_eq!(to_bytes(&publish), golden);
        assert_eq!(from_bytes::<Command>(&golden), Ok(publish));
    }

    /// Behaviour: a name outside slot syntax and a payload over its cap are refused; the caps themselves pass.
    /// Why: the host bounds what one message costs before it queues it.
    #[test]
    fn interface_commands_are_checked() {
        let send = |interface: &str, length: usize| InterfaceCommand::Send {
            interface: interface.to_owned(),
            major: 1,
            kind: 0,
            bytes: vec![0; length],
        };
        assert_eq!(send("transit.fares", MAX_INTERFACE_MESSAGE_BYTES).check(), Ok(()));
        assert!(send("transit.fares", MAX_INTERFACE_MESSAGE_BYTES + 1).check().is_err());
        assert!(send("Transit", 0).check().is_err());
        assert!(send("", 0).check().is_err());
        let publish =
            |length: usize| InterfaceCommand::Publish { interface: "a".to_owned(), major: 0, bytes: vec![0; length] };
        assert_eq!(publish(MAX_READ_MODEL_BYTES).check(), Ok(()));
        assert!(publish(MAX_READ_MODEL_BYTES + 1).check().is_err());
    }
}
