//! What a long job says to the game while it runs (API 1.1).

use crate::wire::wire_enum;

/// Sent from a long job's own store. Always allowed to the job that sends it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum JobCommand {
    /// How far the job is, shown by the game's progress bar: `done` of `total` steps.
    Progress { done: u32, total: u32 },
    /// The job gives up; the game drops its output.
    Cancel,
}

wire_enum!(JobCommand { 0 => Progress { done, total }, 1 => Cancel });

impl JobCommand {
    /// Whether the host takes the command: progress no further than its total.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            JobCommand::Progress { done, total } if done > total => {
                Err(format!("a progress of {done} is past its total of {total}"))
            }
            JobCommand::Progress { .. } | JobCommand::Cancel => Ok(()),
        }
    }
}
