//! Release-mode micro-benchmarks of the engine's hot paths.
//!
//! Every benchmark builds its state once, then runs one iteration of its workload repeatedly:
//! a warmup phase calibrates how many iterations one timed sample needs, and the samples are
//! reduced to mean, median (p50) and p95 nanoseconds per operation. Each iteration also returns a
//! checksum of what it computed, which keeps the optimizer from discarding the work and doubles as a
//! behaviour fingerprint: a refactor that changes a checksum changed the results, not just the speed.
//!
//! Results are written as JSON ([`report::Report`]) and two reports can be compared side by side
//! ([`report::compare`]), so every refactoring wave can show it costs no performance.

pub mod cli;
pub mod harness;
pub mod json;
pub mod report;
pub mod workloads;
