//! Bulk world edits (API 1.1): a bracket inside which the game defers its per-edit rebuilds, and founding a city.

use crate::types::{Date, Money};
use crate::wire::wire_enum;

/// The longest name of a founded city, in bytes.
pub const CITY_NAME_BYTES: usize = 64;

/// Needs `world-write` and `world_edit_bulk`.
#[derive(Clone, PartialEq, Debug)]
pub enum WorldEditCommand {
    /// Opens a bulk bracket: until [`WorldEditCommand::EndBulk`], the game defers model and connection rebuilds and
    /// the per-call command caps rise. A second `BeginBulk` inside a bracket is ignored.
    BeginBulk,
    /// Closes the bracket and runs the deferred rebuilds once.
    EndBulk,
    /// Founds the open, unfounded city tile with a name, its starting funds and its date.
    FoundCity { name: String, funds: Money, date: Date },
}

wire_enum!(WorldEditCommand { 0 => BeginBulk, 1 => EndBulk, 2 => FoundCity { name, funds, date } });

impl WorldEditCommand {
    /// Whether the host takes the command: a city name of 1..=[`CITY_NAME_BYTES`] bytes with no control
    /// character, and funds that are not negative.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            WorldEditCommand::FoundCity { name, funds, .. } => {
                if name.trim().is_empty() || name.len() > CITY_NAME_BYTES || name.chars().any(char::is_control) {
                    return Err(format!("a city name is one line of 1..={CITY_NAME_BYTES} bytes"));
                }
                if funds.0 < 0 {
                    return Err(format!("a city cannot be founded with {} in debt", funds.0));
                }
                Ok(())
            }
            WorldEditCommand::BeginBulk | WorldEditCommand::EndBulk => Ok(()),
        }
    }
}
