//! The events API 1.3 adds: the receipt of a command the game did not carry out (hook 74).
//!
//! A command a mod sends is checked when its call ends. Most refusals only reach the mod's log; a refused system
//! command also comes back as a typed receipt, so a mod can react to it in code instead of waiting for an effect that
//! never comes.

use crate::types::SystemId;
use crate::wire::wire_struct;

/// What became of a command, as [`CommandReceiptEvent::status`] carries it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum ReceiptStatus {
    /// The game carried the command out.
    CarriedOut = 0,
    /// The game refused the command; [`CommandReceiptEvent::reason`] says why. Nothing of it took effect.
    Refused = 1,
}

/// Why a command was refused, as [`CommandReceiptEvent::reason`] carries it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum ReceiptReason {
    /// Nothing to report (a command that was carried out).
    None = 0,
    /// The system is not one the mod owns: neither added by it nor taken over by it.
    NotOwned = 1,
    /// The mod owns the system, but nothing in this build of the game handles commands to it.
    NoHandler = 2,
}

impl ReceiptStatus {
    /// The status of a wire byte; `None` for a byte no status has.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<ReceiptStatus> {
        match byte {
            0 => Some(ReceiptStatus::CarriedOut),
            1 => Some(ReceiptStatus::Refused),
            _ => None,
        }
    }
}

impl ReceiptReason {
    /// The reason of a wire byte; `None` for a byte no reason has.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<ReceiptReason> {
        match byte {
            0 => Some(ReceiptReason::None),
            1 => Some(ReceiptReason::NotOwned),
            2 => Some(ReceiptReason::NoHandler),
            _ => None,
        }
    }
}

/// A command of the mod was answered (hook 74): delivered to the sender only, after the step it was sent in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CommandReceiptEvent {
    /// The system the command was sent to.
    pub system: SystemId,
    /// The command number the mod sent to it.
    pub command: u32,
    /// A [`ReceiptStatus`] as its byte.
    pub status: u8,
    /// A [`ReceiptReason`] as its byte.
    pub reason: u8,
}

impl CommandReceiptEvent {
    /// The receipt of a refused command to `system`.
    #[must_use]
    pub const fn refused(system: SystemId, command: u32, reason: ReceiptReason) -> CommandReceiptEvent {
        CommandReceiptEvent { system, command, status: ReceiptStatus::Refused as u8, reason: reason as u8 }
    }

    /// The status, when the byte names one.
    #[must_use]
    pub const fn status(&self) -> Option<ReceiptStatus> {
        ReceiptStatus::from_u8(self.status)
    }

    /// The reason, when the byte names one.
    #[must_use]
    pub const fn reason(&self) -> Option<ReceiptReason> {
        ReceiptReason::from_u8(self.reason)
    }
}

wire_struct!(CommandReceiptEvent { system, command, status, reason });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: the receipt encodes to exactly these bytes: the system and the command as little-endian `u32`s,
    /// then the status and the reason bytes. Why: the layout is frozen for 1.x the moment it ships; an older guest's
    /// decoder refuses trailing bytes, so a field added later would silently turn the hook off for it.
    #[test]
    fn the_receipt_layout_is_pinned() {
        let receipt = CommandReceiptEvent::refused(SystemId(0x0102_0304), 0x0a0b_0c0d, ReceiptReason::NoHandler);
        let bytes = to_bytes(&receipt);
        assert_eq!(bytes, [0x04, 0x03, 0x02, 0x01, 0x0d, 0x0c, 0x0b, 0x0a, 0x01, 0x02]);
        assert_eq!(from_bytes::<CommandReceiptEvent>(&bytes), Ok(receipt));
        assert!(from_bytes::<CommandReceiptEvent>(&[bytes.as_slice(), &[0]].concat()).is_err());
    }

    /// Behaviour: the status and reason bytes read back as their names; a byte no name has reads as `None`.
    /// Why: a newer host may add reasons, and an older guest must see them as unknown rather than misread them.
    #[test]
    fn status_and_reason_bytes_name_their_values() {
        let receipt = CommandReceiptEvent::refused(SystemId(7), 3, ReceiptReason::NotOwned);
        assert_eq!((receipt.status(), receipt.reason()), (Some(ReceiptStatus::Refused), Some(ReceiptReason::NotOwned)));
        let unknown = CommandReceiptEvent { system: SystemId(7), command: 3, status: 9, reason: 200 };
        assert_eq!((unknown.status(), unknown.reason()), (None, None));
        assert_eq!(ReceiptStatus::from_u8(0), Some(ReceiptStatus::CarriedOut));
        assert_eq!(ReceiptReason::from_u8(0), Some(ReceiptReason::None));
    }
}
