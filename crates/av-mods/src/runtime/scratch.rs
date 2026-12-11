//! What one call produces before it is known to have succeeded. A call that is cut or panics throws all of it away.

use avenue_mod_api::{CarInstance, Command, JobId, JobKind};

use super::limits::LOG_LINES_PER_CALL;

/// A job a hook asked for.
pub(crate) struct JobRequest {
    pub id: JobId,
    pub kind: JobKind,
    pub input: Vec<u8>,
    pub join_after_ticks: u32,
}

#[derive(Default)]
pub(crate) struct Scratch {
    pub commands: Vec<Command>,
    pub log: Vec<String>,
    pub jobs: Vec<JobRequest>,
    pub cars: Vec<CarInstance>,
}

impl Scratch {
    /// Queues a log line unless the call already queued [`LOG_LINES_PER_CALL`].
    pub fn push_log(&mut self, line: String) {
        if self.log.len() < LOG_LINES_PER_CALL {
            self.log.push(line);
        }
    }

    pub fn clear(&mut self) {
        self.commands.clear();
        self.log.clear();
        self.jobs.clear();
        self.cars.clear();
    }
}
