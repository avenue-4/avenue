//! Jobs that do not fit the per-tick job budget: a mod declaring `[jobs] class = "long"` runs them on a worker of
//! their own, in a store of their own, bounded by the memory and the wall-clock minutes its manifest asks for.

pub mod long;

pub use long::{
    CancelHandle, LONG_JOB_LOG_LINES, LONG_JOB_OUTPUT_BYTES, LONG_JOB_TICK, LongJob, LongJobError, LongJobLimits,
    LongJobModule, LongJobOutput, LongJobRunner,
};
