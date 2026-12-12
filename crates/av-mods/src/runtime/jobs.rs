//! Background jobs: the queue in submission order, the channel their results come back on, and the rule for when
//! a result is due.
//!
//! A region job ([`avenue_mod_api::region_job`]) takes three more stops, all through [`Mods::pump_region_jobs`],
//! which the game calls once a frame with its [`RegionJobHost`]: the request waits until the host packs its source
//! folder, the job's handed-back result waits until the host publishes it, and the published outcome then waits in
//! `ready` for delivery as `JobDone` (by the next tick, or by the pump itself on the region screen, where no tick
//! runs).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use avenue_mod_api::region_job::{RegionFile, RegionJobInput, RegionJobOutput, RegionSnapshot};
use avenue_mod_api::wire::{from_bytes, to_bytes};
use avenue_mod_api::{Hooks, JobHost, JobId, JobKind, Scope};

use super::host::JobHostImpl;
use super::limits::{JOBS_PER_MOD, Job, JobBounds, REGION_JOB_BOUNDS, REGION_JOB_INPUT_BYTES, Spawn, Timing};
use super::mods::Instance;
use super::panic_message;
use super::scratch::JobRequest;
use super::slots::ModKey;
use crate::id::ModId;
use crate::runtime::Mods;
use crate::wasm;
use crate::world::{Order, WorldView};

type Outcome = Result<Vec<u8>, String>;

/// A job that was handed to a worker and whose result is not yet delivered.
#[derive(Clone, Copy)]
pub(crate) struct Pending {
    pub id: JobId,
    pub kind: JobKind,
    pub owner: ModKey,
    pub spawned_step: u64,
    pub join_after_ticks: u32,
}

/// A result that is due, with how late it is.
pub(crate) struct Due {
    pub pending: Pending,
    pub outcome: Outcome,
    pub late_ticks: u32,
}

/// A queued job and the channel its own worker answers on. A worker that panics or is dropped closes the
/// channel, which settles the job as failed instead of leaving the sim thread waiting.
struct Queued {
    pending: Pending,
    receiver: Receiver<Outcome>,
    /// The target folder of a region job; `None` for a plain job.
    region: Option<String>,
}

/// A region job a mod asked for, before the host packed its source.
pub(crate) struct RegionRequest {
    pub id: JobId,
    pub owner: ModId,
    pub kind: JobKind,
    pub source: String,
    pub out: String,
    pub payload: Vec<u8>,
}

/// A region job whose result came back and waits for the host to publish it.
struct Finished {
    pending: Pending,
    outcome: Outcome,
    out: String,
}

/// What the game supplies to run region jobs: reading a region folder and writing one. Both run on the thread that
/// calls [`Mods::pump_region_jobs`].
pub trait RegionJobHost {
    /// The files (and, when the host reads them, the city network cells) of the region folder `source`.
    ///
    /// # Errors
    /// Why the folder cannot be packed (missing, too large, unreadable).
    fn pack(&mut self, source: &str) -> Result<RegionSnapshot, String>;

    /// Writes `files` as the region folder `out`, all or nothing.
    ///
    /// # Errors
    /// Why nothing was written (a refused path, too many files, a failed write).
    fn publish(&mut self, out: &str, files: Vec<RegionFile>) -> Result<(), String>;
}

/// A region job that ended in a pump: its mod, its target folder and the outcome its `JobDone` carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionJobReport {
    pub owner: String,
    pub job: JobId,
    pub kind: JobKind,
    pub out: String,
    pub outcome: RegionJobOutput,
}

pub(crate) struct Jobs {
    queue: VecDeque<Queued>,
    /// The id the next job gets; counts up from 1 for the session, across mods.
    pub next_id: u32,
    spawn: Spawn,
    /// Region jobs waiting for the host to pack their source, in request order.
    requests: Vec<RegionRequest>,
    /// Region jobs whose result waits for the host to publish it.
    finished: Vec<Finished>,
    /// Results that are due as soon as a delivery runs: published region jobs and refused ones.
    ready: Vec<Due>,
}

const WORKER_GONE: &str = "the worker stopped before it answered";

/// The longest wait a job may ask for before its result is due (`join_after_ticks`). A larger value (a mod's
/// `u32::MAX` meaning "whenever") would hold one of the mod's [`JOBS_PER_MOD`](super::limits::JOBS_PER_MOD)
/// slots for good; it is cut to this, so the result comes at most this many ticks after the job started.
pub(crate) const JOIN_AFTER_TICKS_LIMIT: u32 = 3_600;

/// Runs a native mod's job on `input`; a panic in the job settles it as failed with the panic message. Under
/// `bounds` (a region job) the output may be up to `bounds.output_bytes`; a plain job's host keeps its own cap.
fn run_native_job(hooks: &dyn Hooks, kind: JobKind, input: &[u8], bounds: Option<JobBounds>) -> Outcome {
    catch_unwind(AssertUnwindSafe(|| match bounds {
        None => {
            let mut host = JobHostImpl { input, output: Vec::new() };
            hooks.job(kind, &mut host);
            host.output
        }
        Some(bounds) => {
            let mut host = BoundedJobHost { input, output: Vec::new(), output_bytes: bounds.output_bytes };
            hooks.job(kind, &mut host);
            host.output
        }
    }))
    .map_err(|payload| panic_message(&*payload))
}

/// The job host of a native region job: like a plain job's, with the region output bound.
struct BoundedJobHost<'a> {
    input: &'a [u8],
    output: Vec<u8>,
    output_bytes: usize,
}

impl JobHost for BoundedJobHost<'_> {
    fn input(&self) -> &[u8] {
        self.input
    }

    fn output(&mut self, bytes: &[u8]) {
        if bytes.len() <= self.output_bytes {
            self.output = bytes.to_vec();
        }
    }
}

impl Jobs {
    pub fn new(spawn: Spawn) -> Jobs {
        Jobs {
            queue: VecDeque::new(),
            next_id: 1,
            spawn,
            requests: Vec::new(),
            finished: Vec::new(),
            ready: Vec::new(),
        }
    }

    /// How many jobs of mod `owner` are queued (a region job counts from its start until its delivery).
    pub fn queued(&self, owner: ModKey) -> usize {
        self.queue.iter().filter(|queued| queued.pending.owner == owner).count()
            + self.finished.iter().filter(|finished| finished.pending.owner == owner).count()
            + self.ready.iter().filter(|due| due.pending.owner == owner).count()
    }

    /// Keeps a region job of mod `owner` until the next pump packs its source; the new job's id.
    ///
    /// # Errors
    /// When the mod already has [`JOBS_PER_MOD`] region jobs waiting to start.
    pub fn request_region(
        &mut self,
        owner: &ModId,
        kind: JobKind,
        source: String,
        out: String,
        payload: Vec<u8>,
    ) -> Result<JobId, String> {
        if self.requests.iter().filter(|request| request.owner == *owner).count() >= JOBS_PER_MOD {
            return Err(format!("{JOBS_PER_MOD} region jobs are waiting to start already"));
        }
        let id = JobId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        self.requests.push(RegionRequest { id, owner: owner.clone(), kind, source, out, payload });
        Ok(id)
    }

    /// Hands a job of mod `owner` to the spawner and queues it.
    pub fn submit(&mut self, owner: ModKey, request: JobRequest, step: u64, instance: &Instance) {
        self.submit_to(owner, request, step, instance, None);
    }

    /// [`Jobs::submit`], for a region job when `region` names its target folder.
    fn submit_to(
        &mut self,
        owner: ModKey,
        request: JobRequest,
        step: u64,
        instance: &Instance,
        region: Option<String>,
    ) {
        let JobRequest { id, kind, input, join_after_ticks } = request;
        let join_after_ticks = join_after_ticks.min(JOIN_AFTER_TICKS_LIMIT);
        // Only a region job runs under the region bounds; a plain job keeps the runner it always had.
        let bounds = region.is_some().then_some(REGION_JOB_BOUNDS);
        let (sender, receiver) = channel();
        let work: Job = match instance {
            Instance::Native(hooks) => {
                let hooks = Arc::clone(hooks);
                Box::new(move || {
                    let outcome = run_native_job(&*hooks, kind, &input, bounds);
                    // The receiver is dropped only when the mod's jobs are forgotten.
                    let _ = sender.send(outcome);
                })
            }
            Instance::Wasm { module, .. } => {
                let module = module.clone();
                Box::new(move || {
                    let outcome = match bounds {
                        None => wasm::run_job(&module, kind, &input),
                        Some(bounds) => wasm::run_job_within(&module, kind, &input, bounds),
                    };
                    let _ = sender.send(outcome);
                })
            }
            Instance::Content => return,
        };
        (self.spawn)(work);
        let pending = Pending { id, kind, owner, spawned_step: step, join_after_ticks };
        self.queue.push_back(Queued { pending, receiver, region });
    }

    /// Forgets the pending jobs of a mod that is off or unloaded (their workers' answers are dropped with the
    /// receivers). Its region requests are dropped by the next pump, which finds no running mod for them.
    pub fn drop_owner(&mut self, owner: ModKey) {
        self.queue.retain(|queued| queued.pending.owner != owner);
        self.finished.retain(|finished| finished.pending.owner != owner);
        self.ready.retain(|due| due.pending.owner != owner);
    }

    /// How many jobs are queued, across mods, region jobs from their request until their delivery.
    pub fn len(&self) -> usize {
        self.queue.len() + self.requests.len() + self.finished.len() + self.ready.len()
    }

    /// Moves the region jobs whose result has come back to `finished`, in queue order, without waiting for any.
    fn collect_region(&mut self) {
        let mut i = 0;
        while i < self.queue.len() {
            let queued = &self.queue[i];
            if queued.region.is_none() {
                i += 1;
                continue;
            }
            let outcome = match queued.receiver.try_recv() {
                Ok(outcome) => outcome,
                Err(TryRecvError::Disconnected) => Err(WORKER_GONE.to_owned()),
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
            };
            if let Some(Queued { pending, region: Some(out), .. }) = self.queue.remove(i) {
                self.finished.push(Finished { pending, outcome, out });
            }
        }
    }

    /// The results due at `step`, in queue order. Each mod's jobs come in its own submission order: the first
    /// job of a mod that is not due holds back that mod's later ones, never another mod's (a slow job of one mod
    /// does not delay the others). In `Play` a job is due when its result has arrived; in `Deterministic` the call
    /// waits for it. A worker that died without answering settles its job as failed.
    ///
    /// A region job's result is never due here: it moves to `finished` for the host to publish, and its published
    /// outcome comes first in a later call.
    pub fn take_due(&mut self, step: u64, timing: Timing) -> Vec<Due> {
        let mut due = std::mem::take(&mut self.ready);
        let mut held: Vec<ModKey> = Vec::new();
        let mut i = 0;
        while i < self.queue.len() {
            let queued = &self.queue[i];
            let pending = queued.pending;
            if held.contains(&pending.owner) {
                i += 1;
                continue;
            }
            let ready_step = pending.spawned_step + u64::from(pending.join_after_ticks);
            let outcome = if step < ready_step {
                None
            } else {
                match queued.receiver.try_recv() {
                    Ok(outcome) => Some(outcome),
                    Err(TryRecvError::Disconnected) => Some(Err(WORKER_GONE.to_owned())),
                    Err(TryRecvError::Empty) if timing == Timing::Deterministic => {
                        Some(queued.receiver.recv().unwrap_or_else(|_| Err(WORKER_GONE.to_owned())))
                    }
                    Err(TryRecvError::Empty) => None,
                }
            };
            let Some(outcome) = outcome else {
                held.push(pending.owner);
                i += 1;
                continue;
            };
            let removed = self.queue.remove(i);
            if let Some(Queued { region: Some(out), .. }) = removed {
                self.finished.push(Finished { pending, outcome, out });
                continue;
            }
            let late_ticks = u32::try_from(step - ready_step).unwrap_or(u32::MAX);
            due.push(Due { pending, outcome, late_ticks });
        }
        due
    }
}

impl Mods {
    /// The game's once-a-frame turn of the region jobs, with `host` doing the file work:
    ///
    /// 1. each waiting request is packed (the mod's payload and the host's snapshot of its source) and started, or
    ///    settled as `Failed` with the reason (a missing source, an input over [`REGION_JOB_INPUT_BYTES`]); the job
    ///    then runs under [`REGION_JOB_BOUNDS`], not a plain job's bounds;
    /// 2. each region job whose result has come back is published when it is `Published`: the host writes its files
    ///    as the target folder, all or nothing, and the outcome is `Published` with the report and no files, or
    ///    `Failed` with the job's own message or why the host refused;
    /// 3. on the region screen in live play, where no tick runs, the due jobs (these and any other) are delivered as
    ///    `JobDone`; in the city view, and in a deterministic run, the next tick delivers them, at the step it always
    ///    would.
    ///
    /// The ended region jobs are reported in the order they ended. A request whose mod is gone is dropped.
    pub fn pump_region_jobs(
        &mut self,
        host: &mut dyn RegionJobHost,
        world: &dyn WorldView,
        out: &mut Vec<Order>,
    ) -> Vec<RegionJobReport> {
        let mut reports = Vec::new();
        for request in std::mem::take(&mut self.session.jobs.requests) {
            self.start_region_job(host, request, &mut reports);
        }
        self.session.jobs.collect_region();
        for finished in std::mem::take(&mut self.session.jobs.finished) {
            let Finished { pending, outcome, out } = finished;
            let outcome = outcome.map(|bytes| to_bytes(&publish(host, &out, &bytes)));
            if let Some(owner) = self.loaded.get(pending.owner).map(|loaded| loaded.id.as_str().to_owned()) {
                let delivered = match &outcome {
                    Ok(bytes) => from_bytes(bytes).unwrap_or_else(|_| failed(String::new())),
                    Err(message) => failed(format!("the job failed: {message}")),
                };
                reports.push(RegionJobReport { owner, job: pending.id, kind: pending.kind, out, outcome: delivered });
            }
            self.session.jobs.ready.push(Due { pending, outcome, late_ticks: 0 });
        }
        // A deterministic run's jobs keep arriving at a tick only, wherever the game is.
        let live = self.session.timing == Timing::Play;
        if live && world.scope() == Scope::Region && self.session.jobs.len() > 0 {
            self.deliver_jobs(world, out);
            self.session.flush_pending(out);
        }
        reports
    }

    /// Packs and starts one requested region job, or settles it as `Failed` with why it cannot start.
    fn start_region_job(
        &mut self,
        host: &mut dyn RegionJobHost,
        request: RegionRequest,
        reports: &mut Vec<RegionJobReport>,
    ) {
        let RegionRequest { id, owner, kind, source, out, payload } = request;
        let Some(key) = self.key_of(owner.as_str()) else { return };
        let Some(loaded) = self.loaded.get(key) else { return };
        if loaded.is_disabled() {
            return;
        }
        let input = if self.session.jobs.queued(key) >= JOBS_PER_MOD {
            Err(format!("{JOBS_PER_MOD} jobs are queued already"))
        } else {
            host.pack(&source).and_then(|snapshot| {
                let over = |bytes: usize| {
                    format!("the region {source:?} packs to {bytes} bytes, over the {REGION_JOB_INPUT_BYTES} byte region job input cap")
                };
                // Refused before the snapshot is copied into the job's input: the files alone are too many bytes.
                let files = snapshot.files.iter().fold(payload.len(), |sum, file| sum.saturating_add(file.bytes.len()));
                if files > REGION_JOB_INPUT_BYTES {
                    return Err(over(files));
                }
                let bytes = to_bytes(&RegionJobInput { payload, snapshot });
                if bytes.len() > REGION_JOB_INPUT_BYTES {
                    return Err(over(bytes.len()));
                }
                Ok(bytes)
            })
        };
        let pending = Pending { id, kind, owner: key, spawned_step: self.session.step, join_after_ticks: 0 };
        match input {
            Ok(input) => {
                let request = JobRequest { id, kind, input, join_after_ticks: 0 };
                self.session.jobs.submit_to(key, request, self.session.step, &loaded.instance, Some(out));
            }
            Err(message) => {
                let outcome = failed(message);
                self.session.jobs.ready.push(Due { pending, outcome: Ok(to_bytes(&outcome)), late_ticks: 0 });
                reports.push(RegionJobReport { owner: owner.as_str().to_owned(), job: id, kind, out, outcome });
            }
        }
    }
}

fn failed(message: String) -> RegionJobOutput {
    RegionJobOutput::Failed { message }
}

/// What a region job's handed-back `bytes` become once the host is done with them: its files published as `out`, or
/// why not.
fn publish(host: &mut dyn RegionJobHost, out: &str, bytes: &[u8]) -> RegionJobOutput {
    match from_bytes::<RegionJobOutput>(bytes) {
        Ok(RegionJobOutput::Published { report, files }) => match host.publish(out, files) {
            Ok(()) => RegionJobOutput::Published { report, files: Vec::new() },
            Err(why) => failed(format!("the job's files were not published: {why}")),
        },
        Ok(failure @ RegionJobOutput::Failed { .. }) => failure,
        Err(error) => failed(format!("the job's output is not a region job output: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::slots::SlotVec;

    fn queue(
        jobs: &mut Jobs,
        owner: ModKey,
        id: u32,
        spawned_step: u64,
        join_after_ticks: u32,
    ) -> std::sync::mpsc::Sender<Outcome> {
        let (sender, receiver) = channel();
        let pending = Pending { id: JobId(id), kind: JobKind(0), owner, spawned_step, join_after_ticks };
        jobs.queue.push_back(Queued { pending, receiver, region: None });
        sender
    }

    fn ids(due: &[Due]) -> Vec<u32> {
        due.iter().map(|d| d.pending.id.0).collect()
    }

    /// Behaviour: one mod's slow job (no answer yet, or a long `join_after_ticks`) holds back only that mod's later
    /// jobs; another mod's results are delivered on time, and each mod's own order is kept.
    #[test]
    fn aslow_job_holds_back_only_its_own_mod() {
        let mut slots = SlotVec::default();
        let (a, b) = (slots.insert(()), slots.insert(()));
        let mut jobs = Jobs::new(Box::new(|_job| {}));
        let slow = queue(&mut jobs, a, 1, 0, 0);
        let a2 = queue(&mut jobs, a, 2, 0, 0);
        let b1 = queue(&mut jobs, b, 3, 0, 0);
        let _late = queue(&mut jobs, b, 4, 0, 50);
        a2.send(Ok(vec![])).unwrap();
        b1.send(Ok(vec![])).unwrap();
        assert_eq!(ids(&jobs.take_due(1, Timing::Play)), [3], "a's first job holds a's second, not b's");
        assert_eq!(jobs.len(), 3);
        drop(slow);
        assert_eq!(ids(&jobs.take_due(2, Timing::Play)), [1, 2], "a dead worker settles its job and frees a's queue");
        assert_eq!(jobs.len(), 1, "b's job 4 is not due before step 50");
    }

    /// Behaviour: a `join_after_ticks` above the limit is cut to it, so the job does not hold a slot for good.
    #[test]
    fn join_after_ticks_is_clamped() {
        let mut slots = SlotVec::default();
        let a = slots.insert(());
        let mut jobs = Jobs::new(Box::new(|job| job()));
        let hooks: Arc<dyn Hooks> = Arc::new(Nothing);
        let request = JobRequest { id: JobId(1), kind: JobKind(0), input: vec![], join_after_ticks: u32::MAX };
        jobs.submit(a, request, 10, &Instance::Native(hooks));
        assert!(jobs.take_due(10 + u64::from(JOIN_AFTER_TICKS_LIMIT) - 1, Timing::Play).is_empty());
        assert_eq!(ids(&jobs.take_due(10 + u64::from(JOIN_AFTER_TICKS_LIMIT), Timing::Play)), [1]);
    }

    struct Nothing;
    impl Hooks for Nothing {
        fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
    }
}

#[cfg(test)]
mod tests_region;
