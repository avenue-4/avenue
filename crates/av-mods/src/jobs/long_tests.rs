//! The long-job runtime on real guests: it runs off the calling thread and reports progress, a cancel stops a
//! spinning job at once, and the memory and time caps cut a job that passes them.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use avenue_mod_api::{Command, JobCommand, JobKind};

use super::*;

/// The bytes as a wat data string.
fn escaped(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("\\{byte:02x}")).collect()
}

/// A guest whose `mod_job` runs `body`; `data` is put at 4096.
fn guest(body: &str, data: &str) -> String {
    format!(
        r#"(module
  (import "host" "command" (func $command (param i32 i32)))
  (import "host" "log" (func $log (param i32 i32)))
  (import "host" "job_output" (func $job_output (param i32 i32)))
  (import "host" "view" (func $view (param i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 4096) "{data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "mod_job") (param $kind i32) (param $input i32) (param $length i32) {body}))"#
    )
}

fn runner() -> LongJobRunner {
    LongJobRunner::new(Timing::Play).expect("the runner starts")
}

fn spin() -> String {
    guest("(loop $forever (br $forever))", "")
}

/// Behaviour: a long job runs on a worker of its own, every `JobCommand::Progress` reaches the progress callback
/// in order, other commands are counted and not applied, and its output and log come back.
#[test]
fn long_job_runs_on_worker_and_reports_progress() {
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for done in 1..=3 {
        let bytes = avenue_mod_api::wire::to_bytes(&Command::Job(JobCommand::Progress { done, total: 3 }));
        offsets.push((4096 + data.len(), bytes.len()));
        data.extend_from_slice(&bytes);
    }
    let cancel = avenue_mod_api::wire::to_bytes(&Command::Job(JobCommand::Cancel));
    let cancel_at = 4096 + data.len();
    data.extend_from_slice(&cancel);
    let log_at = 4096 + data.len();
    data.extend_from_slice(b"converting");
    let mut body = String::new();
    for (at, length) in &offsets {
        body.push_str(&format!("(call $command (i32.const {at}) (i32.const {length}))\n"));
    }
    body.push_str(&format!("(call $command (i32.const {cancel_at}) (i32.const {}))\n", cancel.len()));
    body.push_str(&format!("(call $log (i32.const {log_at}) (i32.const 10))\n"));
    body.push_str("(call $job_output (local.get $input) (local.get $length))");
    let runner = runner();
    let module = runner.compile(&wat::parse_str(guest(&body, &escaped(&data))).expect("valid text")).expect("compiles");
    let (sender, receiver) = channel();
    let caller = std::thread::current().id();
    let job = runner
        .start(&module, JobKind(1), b"region".to_vec(), LongJobLimits::clamped(1, 1), move |done, total| {
            sender.send((done, total, std::thread::current().id() != caller)).expect("the test listens");
        })
        .expect("the job starts");
    let output = job.wait().expect("the job finishes");
    assert_eq!(output.output, b"region");
    assert_eq!(output.log, vec!["converting".to_owned()]);
    assert_eq!(output.dropped_commands, 1, "only progress is taken from a long job");
    let progress: Vec<(u32, u32, bool)> = receiver.try_iter().collect();
    assert_eq!(progress, vec![(1, 3, true), (2, 3, true), (3, 3, true)]);
}

/// Behaviour: cancelling a spinning job stops it within moments, long before its deadline, as `Cancelled`.
#[test]
fn long_job_cancel_interrupts_via_epoch() {
    let runner = runner();
    let module = runner.compile(&wat::parse_str(spin()).expect("valid text")).expect("compiles");
    let job = runner.start(&module, JobKind(0), Vec::new(), LongJobLimits::clamped(1, 60), |_, _| {}).expect("starts");
    let handle = job.cancel_handle();
    std::thread::sleep(Duration::from_millis(50));
    assert!(!job.is_finished(), "it spins until cancelled");
    let cancelled = Instant::now();
    handle.cancel();
    assert!(handle.is_cancelled());
    assert_eq!(job.wait(), Err(LongJobError::Cancelled));
    assert!(cancelled.elapsed() < Duration::from_secs(2), "stopped in {:?}", cancelled.elapsed());
}

/// Behaviour: a job asking for more memory than its cap is cut as `MemoryCap` (one under the cap runs), a job past
/// its deadline is cut as `TimedOut`, the manifest's numbers are clamped to the engine's range, and a deterministic
/// run has no long jobs.
#[test]
fn long_job_enforces_memory_and_time_caps() {
    let runner = runner();
    // 1 page to start, 32 more (2 MiB) asked for.
    let grow = guest("(drop (memory.grow (i32.const 32)))", "");
    let module = runner.compile(&wat::parse_str(grow).expect("valid text")).expect("compiles");
    let capped = runner.start(&module, JobKind(0), Vec::new(), LongJobLimits::clamped(1, 1), |_, _| {});
    assert_eq!(capped.expect("starts").wait(), Err(LongJobError::MemoryCap { cap_mb: 1 }));
    let roomy = runner.start(&module, JobKind(0), Vec::new(), LongJobLimits::clamped(4, 1), |_, _| {});
    assert!(roomy.expect("starts").wait().is_ok(), "under its cap it runs");

    let module = runner.compile(&wat::parse_str(spin()).expect("valid text")).expect("compiles");
    let limits = LongJobLimits::clamped(1, 1).with_deadline(Duration::from_millis(100));
    let started = Instant::now();
    let job = runner.start(&module, JobKind(0), Vec::new(), limits, |_, _| {}).expect("starts");
    assert_eq!(job.wait(), Err(LongJobError::TimedOut { minutes_or_less: Duration::from_millis(100) }));
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(100) && took < Duration::from_secs(2), "cut after {took:?}");

    assert_eq!(
        LongJobLimits::clamped(0, 0),
        LongJobLimits { memory_bytes: 1 << 20, deadline: Duration::from_secs(60) }
    );
    assert_eq!(
        LongJobLimits::clamped(5_000, 600),
        LongJobLimits { memory_bytes: 2048 << 20, deadline: Duration::from_secs(3_600) }
    );
    let manifest = LongJobs { memory_mb: 256, minutes: 10 };
    assert_eq!(LongJobLimits::of(&manifest), LongJobLimits::clamped(256, 10));
    assert_eq!(LongJobRunner::new(Timing::Deterministic).err(), Some(LongJobError::Deterministic));
}

/// Behaviour: a long job that calls a host function long jobs do not have traps instead of reaching the world.
#[test]
fn a_long_job_has_no_world() {
    let runner = runner();
    let body = "(drop (call $view (i32.const 0) (i32.const 0) (i32.const 0)))";
    let module = runner.compile(&wat::parse_str(guest(body, "")).expect("valid text")).expect("compiles");
    let job = runner.start(&module, JobKind(0), Vec::new(), LongJobLimits::clamped(1, 1), |_, _| {});
    assert!(matches!(job.expect("starts").wait(), Err(LongJobError::Trap(_))));
}
