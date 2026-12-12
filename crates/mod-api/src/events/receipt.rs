//! The events API 1.3 adds: the receipt of a command the game did not carry out (hook 74).
//!
//! A command a mod sends is checked when its call ends. Most refusals only reach the mod's log; a refused system
//! command, and any other command refused for one of the typed [`ReceiptReason`]s, also comes back as a receipt, so a
//! mod can react to it in code instead of waiting for an effect that never comes.

use crate::command::Command;
use crate::support::{LIVE_ONLY, NEEDS_CITY, SIMULATOR_LINE};
use crate::types::SystemId;
use crate::wire::{Wire, wire_struct};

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
    /// The command needs an open city, and none is open (the region view, the menu, the command line).
    NoCity = 3,
    /// The command is carried out only in live play, and this is a deterministic run.
    LiveOnly = 4,
    /// The city is already founded.
    AlreadyFounded = 5,
    /// Saving is disabled for this city.
    SaveDisabled = 6,
    /// A save made for a mod ended too recently; the request was dropped.
    Cooldown = 7,
    /// The command names something another mod owns (a button, a question, a command line).
    NotOwner = 8,
    /// API 1.3: the mod sent more interface messages, or message bytes, in one tick than its quota.
    Quota = 9,
    /// API 1.3: the interface is not one the mod may send on: not in its `[[interfaces]]`, publishing one it only
    /// uses, or using one no running mod provides.
    NotProvided = 10,
    /// API 1.3: the ledger transaction's entries do not sum to zero ([`crate::ledger::UNBALANCED`]).
    Unbalanced = 11,
    /// API 1.3: a `RemoveLineItem` named a line a simulator keeps for itself; only a building-type line can be removed
    /// ([`crate::support::SIMULATOR_LINE`]). The line stays; asking again is refused again.
    SimulatorLine = 12,
}

/// The refusal text the game gives for a founded city ([`ReceiptReason::AlreadyFounded`]).
pub const ALREADY_FOUNDED: &str = "the city is already founded";
/// The refusal text for a city whose saving is disabled ([`ReceiptReason::SaveDisabled`]).
pub const SAVE_DISABLED: &str = "saving is disabled for this city";
/// The refusal text for a save asked within the cooldown of the last one ([`ReceiptReason::Cooldown`]).
pub const SAVE_COOLDOWN: &str = "a save was made for a mod too recently";
/// The refusal text for an interface message past the sender's quota of the tick ([`ReceiptReason::Quota`]).
pub const INTERFACE_QUOTA: &str = "over the interface message quota of this tick";
/// The refusal text for a message or read model on an interface the sender may not use ([`ReceiptReason::NotProvided`]).
pub const NOT_PROVIDED: &str = "the interface is not provided to this mod";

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
            3 => Some(ReceiptReason::NoCity),
            4 => Some(ReceiptReason::LiveOnly),
            5 => Some(ReceiptReason::AlreadyFounded),
            6 => Some(ReceiptReason::SaveDisabled),
            7 => Some(ReceiptReason::Cooldown),
            8 => Some(ReceiptReason::NotOwner),
            9 => Some(ReceiptReason::Quota),
            10 => Some(ReceiptReason::NotProvided),
            11 => Some(ReceiptReason::Unbalanced),
            12 => Some(ReceiptReason::SimulatorLine),
            _ => None,
        }
    }

    /// The typed reason of a refusal the game gave as `why`, when `why` is one of the texts the support table and
    /// this module name; `None` for every other refusal, which only reaches the mod's log.
    #[must_use]
    pub fn of_refusal(why: &str) -> Option<ReceiptReason> {
        Some(match why {
            NEEDS_CITY => ReceiptReason::NoCity,
            LIVE_ONLY => ReceiptReason::LiveOnly,
            ALREADY_FOUNDED => ReceiptReason::AlreadyFounded,
            SAVE_DISABLED => ReceiptReason::SaveDisabled,
            SAVE_COOLDOWN => ReceiptReason::Cooldown,
            INTERFACE_QUOTA => ReceiptReason::Quota,
            NOT_PROVIDED => ReceiptReason::NotProvided,
            crate::ledger::UNBALANCED => ReceiptReason::Unbalanced,
            SIMULATOR_LINE => ReceiptReason::SimulatorLine,
            _ => return None,
        })
    }
}

/// The op id of a command, as [`CommandReceiptEvent::command`] carries it for a command that is not a system
/// command: its group's wire tag ([`crate::command::command_tag`]) in the second byte and the variant's wire tag in
/// the low byte, so `RequestAutoSave` (group 16, variant 2) is `0x1002`. A batch and a system command have no
/// variant byte: their op id is the group tag alone, shifted. The commands that may carry a large payload (exports,
/// attachments and interface messages) are named without encoding it.
#[must_use]
pub fn command_op(command: &Command) -> u32 {
    use crate::command::{InterfaceCommand, StorageCommand, command_tag};
    let group = |tag: u8| u32::from(tag) << 8;
    match command {
        Command::Batch(_) => group(command_tag::BATCH),
        Command::System { .. } => group(command_tag::SYSTEM),
        Command::Export(_) => group(command_tag::EXPORT),
        Command::Storage(storage) => {
            let variant = match storage {
                StorageCommand::SetAttachment { .. } => 0,
                StorageCommand::ClearAttachment { .. } => 1,
                StorageCommand::RequestAutoSave => 2,
            };
            group(command_tag::STORAGE) | variant
        }
        Command::Interface(interface) => {
            let variant = match interface {
                InterfaceCommand::Send { .. } => 0,
                InterfaceCommand::Publish { .. } => 1,
            };
            group(command_tag::INTERFACE) | variant
        }
        other => {
            let mut bytes = Vec::new();
            other.encode(&mut bytes);
            group(bytes[0]) | u32::from(bytes.get(1).copied().unwrap_or(0))
        }
    }
}

/// A command of the mod was answered (hook 74): delivered to the sender only, after the step it was sent in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CommandReceiptEvent {
    /// The system the command was sent to; `SystemId(0)` for a command that is not a system command.
    pub system: SystemId,
    /// The command number the mod sent to the system, or, with `system` 0, the command's [`command_op`].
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

    /// The receipt of a refused `command` that is not a system command: system 0 and the command's [`command_op`].
    #[must_use]
    pub fn refused_command(command: &Command, reason: ReceiptReason) -> CommandReceiptEvent {
        CommandReceiptEvent::refused(SystemId(0), command_op(command), reason)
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

    /// Behaviour: the reasons added for refused commands that are not system commands keep these bytes, 3 to 12, and
    /// read back; 13 is still unknown. Why: the bytes are frozen once shipped, and an older guest must read a newer
    /// reason as unknown.
    #[test]
    fn the_command_reasons_are_pinned() {
        let reasons = [
            (ReceiptReason::NoCity, 3),
            (ReceiptReason::LiveOnly, 4),
            (ReceiptReason::AlreadyFounded, 5),
            (ReceiptReason::SaveDisabled, 6),
            (ReceiptReason::Cooldown, 7),
            (ReceiptReason::NotOwner, 8),
            (ReceiptReason::Quota, 9),
            (ReceiptReason::NotProvided, 10),
            (ReceiptReason::Unbalanced, 11),
            (ReceiptReason::SimulatorLine, 12),
        ];
        for (reason, byte) in reasons {
            assert_eq!(reason as u8, byte, "{reason:?}");
            assert_eq!(ReceiptReason::from_u8(byte), Some(reason));
        }
        assert_eq!(ReceiptReason::from_u8(13), None);
    }

    /// Behaviour: the receipt of a refused autosave request is system 0, op `0x1002` (group 16, variant 2), refused,
    /// reason 4, as these exact bytes; a founding is `0x1402`, a deposit `0x0600`, a batch `0x0000`. Why: a guest
    /// matches the receipt to its command by this number, so it must be the documented one.
    #[test]
    fn a_command_receipt_carries_the_op_id() {
        use crate::command::{EconomyCommand, StorageCommand, WorldEditCommand};
        use crate::types::{Date, Money};
        let save = Command::Storage(StorageCommand::RequestAutoSave);
        let receipt = CommandReceiptEvent::refused_command(&save, ReceiptReason::LiveOnly);
        assert_eq!(to_bytes(&receipt), [0, 0, 0, 0, 0x02, 0x10, 0, 0, 0x01, 0x04]);
        let found = WorldEditCommand::FoundCity { name: "Mega".to_owned(), funds: Money(1), date: Date::default() };
        assert_eq!(command_op(&Command::WorldEdit(found)), 0x1402);
        assert_eq!(command_op(&Command::Economy(EconomyCommand::Deposit(Money(5)))), 0x0600);
        assert_eq!(command_op(&Command::Batch(vec![save])), 0x0000);
    }

    /// Behaviour: the op ids named without encoding (exports and the three storage commands) equal the group and
    /// variant bytes of the command's real encoding. Why: the shortcut must never drift from the wire.
    #[test]
    fn the_unencoded_op_ids_match_the_wire() {
        use crate::attachment::Holder;
        use crate::command::{ExportCommand, InterfaceCommand, StorageCommand};
        let commands = [
            Command::Export(ExportCommand::WriteFile { name: "a.csv".to_owned(), bytes: vec![1; 64] }),
            Command::Storage(StorageCommand::SetAttachment { holder: Holder::City, name: "n".into(), bytes: vec![2] }),
            Command::Storage(StorageCommand::ClearAttachment { holder: Holder::City, name: "n".into() }),
            Command::Storage(StorageCommand::RequestAutoSave),
            Command::Interface(InterfaceCommand::Send { interface: "a".to_owned(), major: 1, kind: 2, bytes: vec![3] }),
            Command::Interface(InterfaceCommand::Publish { interface: "a".to_owned(), major: 1, bytes: vec![3] }),
        ];
        for command in commands {
            let bytes = to_bytes(&command);
            assert_eq!(command_op(&command), (u32::from(bytes[0]) << 8) | u32::from(bytes[1]), "{command:?}");
        }
    }

    /// Behaviour: the refusal texts of the support table and of this module name their reasons; any other text names
    /// none. Why: the host turns exactly these refusals into receipts, and only these.
    #[test]
    fn refusal_texts_name_their_reasons() {
        assert_eq!(ReceiptReason::of_refusal(NEEDS_CITY), Some(ReceiptReason::NoCity));
        assert_eq!(ReceiptReason::of_refusal(LIVE_ONLY), Some(ReceiptReason::LiveOnly));
        assert_eq!(ReceiptReason::of_refusal(ALREADY_FOUNDED), Some(ReceiptReason::AlreadyFounded));
        assert_eq!(ReceiptReason::of_refusal(SAVE_DISABLED), Some(ReceiptReason::SaveDisabled));
        assert_eq!(ReceiptReason::of_refusal(SAVE_COOLDOWN), Some(ReceiptReason::Cooldown));
        assert_eq!(ReceiptReason::of_refusal(INTERFACE_QUOTA), Some(ReceiptReason::Quota));
        assert_eq!(ReceiptReason::of_refusal(NOT_PROVIDED), Some(ReceiptReason::NotProvided));
        assert_eq!(ReceiptReason::of_refusal(crate::ledger::UNBALANCED), Some(ReceiptReason::Unbalanced));
        assert_eq!(ReceiptReason::of_refusal(SIMULATOR_LINE), Some(ReceiptReason::SimulatorLine));
        assert_eq!(ReceiptReason::of_refusal("the bond was refused"), None);
    }

    /// Behaviour: the receipt of a refused `RemoveLineItem` (economy group 6, variant 7) for a simulator's line is
    /// system 0, op `0x0607`, refused, reason 12, as these exact bytes. Why: a guest matches the bytes to stop asking
    /// for that line, so they are frozen once shipped.
    #[test]
    fn a_simulator_line_receipt_has_pinned_bytes() {
        use crate::command::EconomyCommand;
        let remove = Command::Economy(EconomyCommand::RemoveLineItem { department: 3, item: 1 });
        let receipt = CommandReceiptEvent::refused_command(&remove, ReceiptReason::SimulatorLine);
        assert_eq!(to_bytes(&receipt), [0, 0, 0, 0, 0x07, 0x06, 0, 0, 0x01, 0x0c]);
        assert_eq!(
            from_bytes::<CommandReceiptEvent>(&to_bytes(&receipt)).map(|r| r.reason()),
            Ok(Some(ReceiptReason::SimulatorLine))
        );
    }
}
