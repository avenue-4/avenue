//! The limits a mod runs under, the two ways of keeping time, and the worker hand-off.

use std::collections::VecDeque;
use std::time::Duration;

/// Wall time a call may take, in microseconds. A hang guard only: fuel ([`CALL_FUEL`]) is the deterministic
/// per-call budget and cuts a runaway loop first; the wall clock is there for a call stuck where fuel is not
/// spent, and is long enough that the OS scheduler parking the sim thread mid-call never cuts a healthy mod.
pub const CALL_DEADLINE_US: u32 = 25_000;
/// Fuel of one wasm call.
pub const CALL_FUEL: u64 = 20_000_000;
/// Fuel of one wasm job.
pub const JOB_FUEL: u64 = 4 * CALL_FUEL;
/// The period of the epoch ticker, in microseconds. The epoch only guards against a hang (a call is cut within one
/// tick of [`CALL_DEADLINE_US`]), so a coarse tick keeps the ticker thread at 200 wake-ups a second.
pub const EPOCH_TICK_US: u64 = 5_000;
/// Epoch ticks a wasm call may last: the ticks in the call deadline, plus one because the call starts part of the
/// way through a tick, so the cut lands at most one tick after the deadline.
pub const EPOCH_DEADLINE_TICKS: u64 = CALL_DEADLINE_US as u64 / EPOCH_TICK_US + 1;
/// Cut calls a mod may have inside [`CUT_WINDOW_TICKS`]; the one that reaches this count switches it off. A cut
/// call is void and its instance is rebuilt, so an occasional cut costs the mod one call, not its session.
pub const CUT_LIMIT: usize = 3;
/// The ticks a cut is remembered for.
pub const CUT_WINDOW_TICKS: u64 = 600;
/// Clean steps in a row (no overrun, no cut) after which a throttled mod steps one level back down: 4 to 2, 2 to
/// running.
pub const STEP_DOWN_CLEAN_STEPS: u32 = 200;
/// The memory a wasm store may hold in all its linear memories together, in bytes.
pub const MEMORY_LIMIT: usize = 64 << 20;
/// The most of a tick's time the admitted shares may add up to.
pub const SHARE_CAP: f32 = 0.05;
/// The share a mod that declares none is held to: a fraction of a step. It is not admitted against
/// [`SHARE_CAP`] (it takes nothing from the mods that declare one), but a mod that goes over it still climbs the
/// throttle levels, so an undeclared hook flood cannot eat the step.
pub const DEFAULT_SHARE: f32 = 0.05;
/// Elements a wasm table may grow to.
pub const TABLE_ELEMENTS_LIMIT: usize = 100_000;
/// Log lines kept per mod.
pub const LOG_LINES: usize = 256;
/// The longest log line, in bytes; a longer one is cut at a character boundary and marked.
pub const LOG_LINE_BYTES: usize = 1024;
/// The most bytes one attachment record may hold; a larger one is dropped.
pub const ATTACHMENT_BYTES: usize = 64 << 10;
/// The most bytes one command may take from a guest: an attachment plus its holder and name.
pub const COMMAND_BYTES: usize = ATTACHMENT_BYTES + 1024;
/// The most bytes a batch, lot, terrain or overlay command may take from a guest.
pub const LARGE_COMMAND_BYTES: usize = 1 << 20;
/// The most bytes of input one job may carry; a larger request is dropped.
pub const JOB_INPUT_BYTES: usize = 1 << 20;
/// The most bytes one job may hand back to the host.
pub const JOB_OUTPUT_BYTES: usize = 16 << 20;
/// The most bytes of input one region job may carry: its payload and the snapshot of a whole region folder (every
/// file, the city saves included). A larger region is refused by name before its files are copied.
pub const REGION_JOB_INPUT_BYTES: usize = 96 << 20;
/// The most bytes one region job may hand back: the files of the target folder.
pub const REGION_JOB_OUTPUT_BYTES: usize = 96 << 20;
/// The memory the store of one region job may hold: room for its input and its output side by side, and the work
/// between them.
pub const REGION_JOB_STORE_BYTES: usize = 256 << 20;

/// The bounds one job runs under: what it may take in, hand back, and hold while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobBounds {
    /// The most bytes of input.
    pub input_bytes: usize,
    /// The most bytes of output. A wasm guest's plain job is also held to [`ANSWER_BYTES`] by `job_output`.
    pub output_bytes: usize,
    /// The most bytes of linear memory the job's wasm store may hold.
    pub store_bytes: usize,
    /// The wall time a wasm job may take in play; past it the job is cut and fails. A deterministic run has no wall
    /// clock: only fuel ends a job there.
    pub deadline: Duration,
}

impl JobBounds {
    /// Epoch ticks a wasm job under these bounds may last in play: the ticks in its deadline, plus one because the
    /// job starts part of the way through a tick.
    #[must_use]
    pub const fn deadline_ticks(self) -> u64 {
        let micros = self.deadline.as_micros();
        let ticks = micros / EPOCH_TICK_US as u128;
        if ticks >= u64::MAX as u128 { u64::MAX } else { ticks as u64 + 1 }
    }
}

/// The bounds of a plain job (`spawn_job`).
pub const JOB_BOUNDS: JobBounds = JobBounds {
    input_bytes: JOB_INPUT_BYTES,
    output_bytes: JOB_OUTPUT_BYTES,
    store_bytes: MEMORY_LIMIT,
    deadline: Duration::from_micros(JOB_DEADLINE_US),
};
/// The wall time a region job may take in play: converting a whole region on a worker takes far longer than a plain
/// job's [`JOB_DEADLINE_US`], and an endless one must still end.
pub const REGION_JOB_DEADLINE: Duration = Duration::from_secs(300);
/// The bounds of a region job (`SpawnRegionJob`): a whole region in, a whole region out, and minutes to do it. Only
/// region jobs get them.
pub const REGION_JOB_BOUNDS: JobBounds = JobBounds {
    input_bytes: REGION_JOB_INPUT_BYTES,
    output_bytes: REGION_JOB_OUTPUT_BYTES,
    store_bytes: REGION_JOB_STORE_BYTES,
    deadline: REGION_JOB_DEADLINE,
};
/// The most bytes a job or a hook may answer with.
pub const ANSWER_BYTES: usize = 1 << 20;
/// The most bytes one declaration or one query argument may take from a guest.
pub const DECLARATION_BYTES: usize = 64 << 10;
/// The most declarations of one kind (attachments, settings, job kinds, systems) a guest may make; subscriptions
/// and shares are counted the same way. One more traps the registration.
pub const MAX_DECLARATIONS_PER_KIND: usize = 256;
/// Bytes a host import copies for one unit of guest fuel (every copy also costs one unit).
pub const BYTES_PER_FUEL: u64 = 64;
/// The most commands one call may queue; the rest are dropped.
pub const COMMANDS_PER_CALL: usize = 16_384;
/// The most log lines one call may queue (only the last [`LOG_LINES`] are kept anyway); the rest are dropped.
pub const LOG_LINES_PER_CALL: usize = LOG_LINES;
/// The most cars one draw call may queue; the rest are dropped.
pub const CARS_PER_CALL: usize = 16_384;
/// The most bytes of commands one call may queue together; the rest are dropped.
pub const COMMAND_BYTES_PER_CALL: usize = 4 << 20;
/// The wall time a job may take in play, in microseconds. Jobs run on workers, so it is far longer than a call's.
pub const JOB_DEADLINE_US: u64 = 2_000_000;
/// The wall time reading a module's settings schema may take on an engine that does not count fuel, in
/// microseconds: far above what the largest schema the rules accept needs, short enough that a module looping in
/// `avenue_describe_settings` holds up its load by a quarter of a second at most.
pub const DESCRIBE_DEADLINE_US: u64 = 250_000;
/// Epoch ticks reading a settings schema may last on an engine that does not count fuel.
pub const DESCRIBE_DEADLINE_TICKS: u64 = DESCRIBE_DEADLINE_US / EPOCH_TICK_US + 1;
/// The most jobs one mod may have queued; the next request is dropped.
pub const JOBS_PER_MOD: usize = 64;
/// The most bytes a `mod.wasm` entry may have.
pub const CODE_BYTES: u64 = 64 << 20;
/// The most bytes the compiled-module cache keeps on disk; past it the oldest entries go first.
pub const AOT_CACHE_BYTES: u64 = 256 << 20;

/// How time reaches decisions. `Play` uses wall time; `Deterministic` uses fuel and blocks on jobs, so a run
/// repeats exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Play,
    Deterministic,
}

/// Cuts a log line to [`LOG_LINE_BYTES`] at a character boundary, marking the cut.
pub fn fit_line(line: &str) -> String {
    if line.len() <= LOG_LINE_BYTES {
        return line.to_owned();
    }
    let mut end = LOG_LINE_BYTES;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [line cut at {LOG_LINE_BYTES} bytes]", &line[..end])
}

/// The cuts of one mod in the last [`CUT_WINDOW_TICKS`] ticks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CutWindow {
    /// The step of each remembered cut, oldest first.
    steps: VecDeque<u64>,
}

impl CutWindow {
    /// Records a cut at `step`, forgets the ones that left the window, and returns how many are left in it.
    pub fn record(&mut self, step: u64) -> usize {
        while self.steps.front().is_some_and(|&first| step.saturating_sub(first) >= CUT_WINDOW_TICKS) {
            self.steps.pop_front();
        }
        self.steps.push_back(step);
        self.steps.len()
    }
}

/// A unit of work for a worker thread.
pub type Job = Box<dyn FnOnce() + Send + 'static>;
/// Hands a job to a worker.
pub type Spawn = Box<dyn Fn(Job) + Send>;

/// A spawner that runs the job at once on the caller.
pub fn run_inline() -> Spawn {
    Box::new(|job| job())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // The deadlines are constants on purpose: the test pins their relation.
    #[allow(clippy::assertions_on_constants)]
    fn the_wall_clock_is_a_hang_guard_not_a_budget() {
        // Scheduler jitter is milliseconds; the deadline must sit well above it.
        assert!(CALL_DEADLINE_US >= 25_000);
        assert!(EPOCH_DEADLINE_TICKS * EPOCH_TICK_US >= u64::from(CALL_DEADLINE_US));
        assert!((EPOCH_DEADLINE_TICKS - 1) * EPOCH_TICK_US <= u64::from(CALL_DEADLINE_US));
    }

    /// Behaviour: the epoch ticker wakes at most 200 times a second and a call is still cut within one tick of its
    /// deadline. Why: the ticker runs for as long as any wasm mod is loaded, so a 1 ms period cost a thousand
    /// wake-ups a second for a guard that only has to catch a hang of 25 ms.
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn the_epoch_tick_is_coarse() {
        assert!(EPOCH_TICK_US >= 5_000);
        assert!(EPOCH_DEADLINE_TICKS * EPOCH_TICK_US <= u64::from(CALL_DEADLINE_US) + EPOCH_TICK_US);
        assert!(JOB_BOUNDS.deadline_ticks() * EPOCH_TICK_US >= JOB_DEADLINE_US);
        assert!(DESCRIBE_DEADLINE_TICKS * EPOCH_TICK_US >= DESCRIBE_DEADLINE_US);
        assert!((DESCRIBE_DEADLINE_TICKS - 1) * EPOCH_TICK_US <= DESCRIBE_DEADLINE_US);
    }

    /// Behaviour: a region job's store holds its whole input and its whole output at once, its bounds are larger
    /// than a plain job's on every axis, and a plain job keeps the 1 MiB / 16 MiB / 64 MiB it always had.
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn a_region_job_has_room_for_a_whole_region_and_plain_jobs_keep_theirs() {
        assert_eq!(
            (JOB_BOUNDS.input_bytes, JOB_BOUNDS.output_bytes, JOB_BOUNDS.store_bytes),
            (1 << 20, 16 << 20, 64 << 20)
        );
        assert_eq!(
            (REGION_JOB_BOUNDS.input_bytes, REGION_JOB_BOUNDS.output_bytes, REGION_JOB_BOUNDS.store_bytes),
            (96 << 20, 96 << 20, 256 << 20)
        );
        assert!(REGION_JOB_STORE_BYTES >= REGION_JOB_INPUT_BYTES + REGION_JOB_OUTPUT_BYTES);
        assert!(REGION_JOB_BOUNDS.input_bytes > JOB_BOUNDS.input_bytes);
        assert!(REGION_JOB_BOUNDS.output_bytes > JOB_BOUNDS.output_bytes);
        assert!(REGION_JOB_BOUNDS.store_bytes > JOB_BOUNDS.store_bytes);
    }

    /// Behaviour: a plain job keeps its 2 s play deadline (the ticks it always had) and a region job gets 300 s.
    #[test]
    fn a_region_job_gets_five_minutes_and_a_plain_job_keeps_two_seconds() {
        assert_eq!(JOB_BOUNDS.deadline, Duration::from_secs(2));
        assert_eq!(JOB_BOUNDS.deadline_ticks(), JOB_DEADLINE_US / EPOCH_TICK_US + 1, "the ticks it always had");
        assert_eq!(REGION_JOB_BOUNDS.deadline, Duration::from_secs(300));
        assert_eq!(REGION_JOB_BOUNDS.deadline_ticks(), 300_000_000 / EPOCH_TICK_US + 1);
    }

    #[test]
    fn cuts_inside_the_window_add_up() {
        let mut window = CutWindow::default();
        assert_eq!(window.record(10), 1);
        assert_eq!(window.record(11), 2);
        assert_eq!(window.record(10 + CUT_WINDOW_TICKS - 1), 3);
    }

    #[test]
    fn cuts_older_than_the_window_are_forgotten() {
        let mut window = CutWindow::default();
        assert_eq!(window.record(0), 1);
        assert_eq!(window.record(1), 2);
        // Step 600 is a full window after step 0: that cut is gone, the one at step 1 is not.
        assert_eq!(window.record(CUT_WINDOW_TICKS), 2);
        // A mod that is cut now and then, spaced wider than the window, never reaches the limit.
        let mut sparse = CutWindow::default();
        for n in 0..100 {
            assert_eq!(sparse.record(n * CUT_WINDOW_TICKS), 1);
        }
    }
}
