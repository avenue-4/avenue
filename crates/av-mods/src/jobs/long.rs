//! The long-job runtime. A long job runs a wasm mod's `mod_job` on a thread of its own, in a store of its own that
//! no hook call shares, under two caps from the manifest: the memory of the instance (`[jobs] memory_mb`) and a
//! wall-clock deadline (`[jobs] minutes`). Both are clamped to what the engine allows whatever the manifest says.
//!
//! Time is checked by coarse epoch interruption: one ticker per runner moves the engine's epoch every
//! [`LONG_JOB_TICK`], and at each tick a running job looks at its deadline and its cancel flag. Cancelling
//! ([`CancelHandle::cancel`]) sets the flag and moves the epoch at once, so a spinning job stops within one check
//! rather than one tick. A job reports progress with `JobCommand::Progress { done, total }` through the `command`
//! import; the runner hands it to the progress callback. Its output is what it last gave `job_output`.
//!
//! Long jobs are a Play feature: their deadline is wall time, so a deterministic run refuses them
//! ([`LongJobError::Deterministic`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use avenue_mod_api::{Command, JobCommand, JobKind, Wire};
use wasmtime::{Caller, Config, Engine, Linker, Memory, Module, ResourceLimiter, Store, UpdateDeadline};

use crate::manifest::{LONG_JOB_MEMORY_MB_MAX, LONG_JOB_MINUTES_MAX, LongJobs};
use crate::names::{EXPORT_ALLOC, EXPORT_JOB, EXPORT_MEMORY};
use crate::runtime::Timing;

/// How often the runner's ticker moves the epoch: how coarse the deadline and how late a cancel is at worst
/// without its own epoch bump.
pub const LONG_JOB_TICK: Duration = Duration::from_millis(25);
/// The most bytes a long job's output may hold; a longer `job_output` cuts the job.
pub const LONG_JOB_OUTPUT_BYTES: usize = 64 << 20;
/// The most log lines a long job keeps; later lines are dropped.
pub const LONG_JOB_LOG_LINES: usize = 256;
/// The most bytes of one command or log line a long job may hand over.
const LONG_JOB_COMMAND_BYTES: u32 = 64 << 10;
/// The most tables (and table elements) a long job's instance may have.
const LONG_JOB_TABLES: usize = 4;
const LONG_JOB_TABLE_ELEMENTS: usize = 1 << 20;

const MIB: usize = 1 << 20;

/// The caps of one long job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LongJobLimits {
    /// The most bytes of linear memory the instance may have.
    pub memory_bytes: usize,
    /// How long the job may run before it is cut.
    pub deadline: Duration,
}

impl LongJobLimits {
    /// The caps a manifest's `[jobs]` asks for, clamped to 1..=[`LONG_JOB_MEMORY_MB_MAX`] MiB and
    /// 1..=[`LONG_JOB_MINUTES_MAX`] minutes.
    #[must_use]
    pub fn of(jobs: &LongJobs) -> LongJobLimits {
        LongJobLimits::clamped(jobs.memory_mb, jobs.minutes)
    }

    /// `memory_mb` MiB and `minutes` minutes, each clamped to the engine's range.
    #[must_use]
    pub fn clamped(memory_mb: u32, minutes: u32) -> LongJobLimits {
        let memory_mb = memory_mb.clamp(1, LONG_JOB_MEMORY_MB_MAX);
        let minutes = minutes.clamp(1, LONG_JOB_MINUTES_MAX);
        LongJobLimits {
            memory_bytes: usize::try_from(memory_mb).unwrap_or(usize::MAX).saturating_mul(MIB),
            deadline: Duration::from_secs(u64::from(minutes) * 60),
        }
    }

    /// The same memory cap with another deadline (shorter than a minute only in tests of the deadline itself).
    #[must_use]
    pub fn with_deadline(self, deadline: Duration) -> LongJobLimits {
        LongJobLimits { deadline, ..self }
    }
}

/// Why a long job ended without an output.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LongJobError {
    #[error("long jobs run on the wall clock, which a deterministic run does not have")]
    Deterministic,
    #[error("the long job's module does not compile or start: {0}")]
    Start(String),
    #[error("the long job was cancelled")]
    Cancelled,
    #[error("the long job ran past its {minutes_or_less:?} deadline")]
    TimedOut { minutes_or_less: Duration },
    #[error("the long job asked for more than its {cap_mb} MiB of memory")]
    MemoryCap { cap_mb: usize },
    #[error("the long job trapped: {0}")]
    Trap(String),
    #[error("the long job's worker stopped before it answered")]
    WorkerGone,
}

/// What a long job gave back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LongJobOutput {
    /// What it last gave `job_output`.
    pub output: Vec<u8>,
    /// Its log lines, at most [`LONG_JOB_LOG_LINES`].
    pub log: Vec<String>,
    /// The commands other than `JobCommand::Progress` it sent; a long job runs off the sim thread, so they are not
    /// applied.
    pub dropped_commands: u32,
}

/// Stops a long job: the flag it checks at each epoch, and an epoch bump so the check comes now.
#[derive(Clone)]
pub struct CancelHandle {
    flag: Arc<AtomicBool>,
    engine: Engine,
}

impl CancelHandle {
    /// Asks the job to stop; it ends with [`LongJobError::Cancelled`] at its next epoch check.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.engine.increment_epoch();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// A long job on its worker.
pub struct LongJob {
    cancel: CancelHandle,
    worker: JoinHandle<Result<LongJobOutput, LongJobError>>,
}

impl LongJob {
    /// The handle that cancels this job, for another thread (the UI's cancel button).
    #[must_use]
    pub fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }

    /// Waits for the job to end.
    ///
    /// # Errors
    /// Why the job gave no output.
    pub fn wait(self) -> Result<LongJobOutput, LongJobError> {
        self.worker.join().unwrap_or(Err(LongJobError::WorkerGone))
    }
}

/// A module compiled for long jobs (by the runner's engine).
#[derive(Clone)]
pub struct LongJobModule {
    module: Module,
}

/// The engine of long jobs and the ticker that moves its epoch. Dropping it stops the ticker; jobs still running
/// keep their engine and are then cut only by a cancel.
pub struct LongJobRunner {
    engine: Engine,
    stop: Arc<AtomicBool>,
    ticker: Option<JoinHandle<()>>,
}

impl Drop for LongJobRunner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
    }
}

/// What the store of one long job holds.
struct JobState {
    limiter: Limiter,
    memory: Option<Memory>,
    output: Vec<u8>,
    log: Vec<String>,
    dropped_commands: u32,
    progress: Box<dyn FnMut(u32, u32) + Send>,
}

/// The memory and table caps of a long job's store; remembers whether the memory cap was hit.
struct Limiter {
    memory_bytes: usize,
    memory_hit: bool,
}

impl ResourceLimiter for Limiter {
    fn memory_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        if desired > self.memory_bytes {
            self.memory_hit = true;
            return Err(wasmtime::Error::msg("the long job's memory cap"));
        }
        Ok(true)
    }

    fn table_growing(&mut self, _current: usize, desired: usize, _maximum: Option<usize>) -> wasmtime::Result<bool> {
        Ok(desired <= LONG_JOB_TABLE_ELEMENTS)
    }

    fn instances(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        LONG_JOB_TABLES
    }

    fn memories(&self) -> usize {
        1
    }
}

impl LongJobRunner {
    /// A runner with its engine and ticker.
    ///
    /// # Errors
    /// [`LongJobError::Deterministic`] in a deterministic run; [`LongJobError::Start`] when the engine cannot be
    /// made.
    pub fn new(timing: Timing) -> Result<LongJobRunner, LongJobError> {
        if timing == Timing::Deterministic {
            return Err(LongJobError::Deterministic);
        }
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).map_err(|error| LongJobError::Start(error.to_string()))?;
        let stop = Arc::new(AtomicBool::new(false));
        let ticker = {
            let (engine, stop) = (engine.clone(), Arc::clone(&stop));
            std::thread::Builder::new()
                .name("long-job-ticker".to_owned())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(LONG_JOB_TICK);
                        engine.increment_epoch();
                    }
                })
                .map_err(|error| LongJobError::Start(error.to_string()))?
        };
        Ok(LongJobRunner { engine, stop, ticker: Some(ticker) })
    }

    /// Compiles a long job's module.
    ///
    /// # Errors
    /// [`LongJobError::Start`] when the bytes are not a module.
    pub fn compile(&self, wasm: &[u8]) -> Result<LongJobModule, LongJobError> {
        let module = Module::new(&self.engine, wasm).map_err(|error| LongJobError::Start(error.to_string()))?;
        Ok(LongJobModule { module })
    }

    /// Starts `kind` of `module` on `input` on a new worker, under `limits`. `progress` gets every
    /// `JobCommand::Progress { done, total }`, on the worker.
    ///
    /// # Errors
    /// [`LongJobError::Start`] when the worker cannot be started.
    pub fn start(
        &self,
        module: &LongJobModule,
        kind: JobKind,
        input: Vec<u8>,
        limits: LongJobLimits,
        progress: impl FnMut(u32, u32) + Send + 'static,
    ) -> Result<LongJob, LongJobError> {
        let cancel = CancelHandle { flag: Arc::new(AtomicBool::new(false)), engine: self.engine.clone() };
        let (engine, module, flag) = (self.engine.clone(), module.module.clone(), Arc::clone(&cancel.flag));
        let progress: Box<dyn FnMut(u32, u32) + Send> = Box::new(progress);
        let worker = std::thread::Builder::new()
            .name("long-job".to_owned())
            .spawn(move || run(&engine, &module, kind, &input, limits, flag, progress))
            .map_err(|error| LongJobError::Start(error.to_string()))?;
        Ok(LongJob { cancel, worker })
    }
}

/// Why the epoch callback stopped the job.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    Cancelled,
    TimedOut,
}

/// The body of a long job's worker.
fn run(
    engine: &Engine,
    module: &Module,
    kind: JobKind,
    input: &[u8],
    limits: LongJobLimits,
    cancel: Arc<AtomicBool>,
    progress: Box<dyn FnMut(u32, u32) + Send>,
) -> Result<LongJobOutput, LongJobError> {
    let state = JobState {
        limiter: Limiter { memory_bytes: limits.memory_bytes, memory_hit: false },
        memory: None,
        output: Vec::new(),
        log: Vec::new(),
        dropped_commands: 0,
        progress,
    };
    let mut store = Store::new(engine, state);
    store.limiter(|state| &mut state.limiter);
    let stopped: Arc<std::sync::Mutex<Option<Stop>>> = Arc::new(std::sync::Mutex::new(None));
    let started = Instant::now();
    {
        let stopped = Arc::clone(&stopped);
        store.epoch_deadline_callback(move |_| {
            let why = if cancel.load(Ordering::SeqCst) {
                Some(Stop::Cancelled)
            } else if started.elapsed() >= limits.deadline {
                Some(Stop::TimedOut)
            } else {
                None
            };
            match why {
                Some(why) => {
                    *stopped.lock().map_err(|_| wasmtime::Error::msg("the stop flag is poisoned"))? = Some(why);
                    Ok(UpdateDeadline::Interrupt)
                }
                None => Ok(UpdateDeadline::Continue(1)),
            }
        });
    }
    store.set_epoch_deadline(1);
    let result = call_job(&mut store, module, kind, input);
    let stop = stopped.lock().ok().and_then(|stop| *stop);
    let state = store.into_data();
    match result {
        Ok(()) => Ok(LongJobOutput { output: state.output, log: state.log, dropped_commands: state.dropped_commands }),
        Err(_) if stop == Some(Stop::Cancelled) => Err(LongJobError::Cancelled),
        Err(_) if stop == Some(Stop::TimedOut) => Err(LongJobError::TimedOut { minutes_or_less: limits.deadline }),
        Err(_) if state.limiter.memory_hit => Err(LongJobError::MemoryCap { cap_mb: limits.memory_bytes / MIB }),
        Err(error) => Err(LongJobError::Trap(error.to_string())),
    }
}

/// Instantiates the module in `store` and runs `mod_job(kind, input)`.
fn call_job(store: &mut Store<JobState>, module: &Module, kind: JobKind, input: &[u8]) -> wasmtime::Result<()> {
    let linker = linker(store.engine(), module)?;
    let instance = linker.instantiate(&mut *store, module)?;
    let memory = instance
        .get_memory(&mut *store, EXPORT_MEMORY)
        .ok_or_else(|| wasmtime::Error::msg("the module exports no memory"))?;
    store.data_mut().memory = Some(memory);
    let alloc = instance.get_typed_func::<u32, u32>(&mut *store, EXPORT_ALLOC)?;
    let job = instance.get_typed_func::<(u32, u32, u32), ()>(&mut *store, EXPORT_JOB)?;
    let length = u32::try_from(input.len())?;
    let pointer = alloc.call(&mut *store, length)?;
    memory.write(&mut *store, usize::try_from(pointer)?, input).map_err(wasmtime::Error::new)?;
    job.call(&mut *store, (kind.0, pointer, length))
}

/// Copies `length` bytes at `pointer` out of the job's memory, at most `cap`.
fn read(caller: &mut Caller<'_, JobState>, pointer: u32, length: u32, cap: u32) -> wasmtime::Result<Vec<u8>> {
    if length > cap {
        return Err(wasmtime::Error::msg("a long job handed over more bytes than allowed"));
    }
    let memory = caller.data().memory.ok_or_else(|| wasmtime::Error::msg("the long job's memory is not set"))?;
    let from = usize::try_from(pointer)?;
    let end = from.checked_add(usize::try_from(length)?).ok_or_else(|| wasmtime::Error::msg("out of bounds"))?;
    memory
        .data(&*caller)
        .get(from..end)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| wasmtime::Error::msg("a long job pointed outside its memory"))
}

/// The imports of a long job: `command` (progress), `log` and `job_output`. Any other import of the module traps
/// when called: a long job has no world and no hooks.
fn linker(engine: &Engine, module: &Module) -> wasmtime::Result<Linker<JobState>> {
    let mut linker = Linker::new(engine);
    linker.func_wrap("host", "command", |mut caller: Caller<'_, JobState>, pointer: u32, length: u32| {
        let bytes = read(&mut caller, pointer, length, LONG_JOB_COMMAND_BYTES)?;
        let mut input = bytes.as_slice();
        let command = Command::decode(&mut input).map_err(|error| wasmtime::Error::msg(error.to_string()))?;
        let state = caller.data_mut();
        match command {
            Command::Job(JobCommand::Progress { done, total }) => (state.progress)(done.min(total), total),
            _ => state.dropped_commands = state.dropped_commands.saturating_add(1),
        }
        Ok(())
    })?;
    linker.func_wrap("host", "log", |mut caller: Caller<'_, JobState>, pointer: u32, length: u32| {
        let bytes = read(&mut caller, pointer, length, LONG_JOB_COMMAND_BYTES)?;
        let state = caller.data_mut();
        if state.log.len() < LONG_JOB_LOG_LINES {
            state.log.push(String::from_utf8_lossy(&bytes).into_owned());
        }
        Ok(())
    })?;
    linker.func_wrap("host", "job_output", |mut caller: Caller<'_, JobState>, pointer: u32, length: u32| {
        let cap = u32::try_from(LONG_JOB_OUTPUT_BYTES).unwrap_or(u32::MAX);
        let bytes = read(&mut caller, pointer, length, cap)?;
        caller.data_mut().output = bytes;
        Ok(())
    })?;
    linker.define_unknown_imports_as_traps(module)?;
    Ok(linker)
}

#[cfg(test)]
#[path = "long_tests.rs"]
mod tests;
