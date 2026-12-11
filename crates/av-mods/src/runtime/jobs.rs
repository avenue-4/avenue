//! Background jobs: the queue in submission order, the channel their results come back on, and the rule for when
//! a result is due.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use avenue_mod_api::{Hooks, JobId, JobKind};

use super::host::JobHostImpl;
use super::limits::{Job, Spawn, Timing};
use super::mods::Instance;
use super::panic_message;
use super::scratch::JobRequest;
use super::slots::ModKey;
use crate::wasm;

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
}

pub(crate) struct Jobs {
    queue: VecDeque<Queued>,
    /// The id the next job gets; counts up from 1 for the session, across mods.
    pub next_id: u32,
    spawn: Spawn,
}

const WORKER_GONE: &str = "the worker stopped before it answered";

/// The longest wait a job may ask for before its result is due (`join_after_ticks`). A larger value (a mod's
/// `u32::MAX` meaning "whenever") would hold one of the mod's [`JOBS_PER_MOD`](super::limits::JOBS_PER_MOD)
/// slots for good; it is cut to this, so the result comes at most this many ticks after the job started.
pub(crate) const JOIN_AFTER_TICKS_LIMIT: u32 = 3_600;

/// Runs a native mod's job on `input`; a panic in the job settles it as failed with the panic message.
fn run_native_job(hooks: &dyn Hooks, kind: JobKind, input: &[u8]) -> Outcome {
    catch_unwind(AssertUnwindSafe(|| {
        let mut host = JobHostImpl { input, output: Vec::new() };
        hooks.job(kind, &mut host);
        host.output
    }))
    .map_err(|payload| panic_message(&*payload))
}

impl Jobs {
    pub fn new(spawn: Spawn) -> Jobs {
        Jobs { queue: VecDeque::new(), next_id: 1, spawn }
    }

    /// How many jobs of mod `owner` are queued.
    pub fn queued(&self, owner: ModKey) -> usize {
        self.queue.iter().filter(|queued| queued.pending.owner == owner).count()
    }

    /// Hands a job of mod `owner` to the spawner and queues it.
    pub fn submit(&mut self, owner: ModKey, request: JobRequest, step: u64, instance: &Instance) {
        let JobRequest { id, kind, input, join_after_ticks } = request;
        let join_after_ticks = join_after_ticks.min(JOIN_AFTER_TICKS_LIMIT);
        let (sender, receiver) = channel();
        let work: Job = match instance {
            Instance::Native(hooks) => {
                let hooks = Arc::clone(hooks);
                Box::new(move || {
                    let outcome = run_native_job(&*hooks, kind, &input);
                    // The receiver is dropped only when the mod's jobs are forgotten.
                    let _ = sender.send(outcome);
                })
            }
            Instance::Wasm { module, .. } => {
                let module = module.clone();
                Box::new(move || {
                    let outcome = wasm::run_job(&module, kind, &input);
                    let _ = sender.send(outcome);
                })
            }
            Instance::Content => return,
        };
        (self.spawn)(work);
        let pending = Pending { id, kind, owner, spawned_step: step, join_after_ticks };
        self.queue.push_back(Queued { pending, receiver });
    }

    /// Forgets the pending jobs of a mod that is off or unloaded (their workers' answers are dropped with the
    /// receivers).
    pub fn drop_owner(&mut self, owner: ModKey) {
        self.queue.retain(|queued| queued.pending.owner != owner);
    }

    /// How many jobs are queued, across mods.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// The results due at `step`, in queue order. Each mod's jobs come in its own submission order: the first
    /// job of a mod that is not due holds back that mod's later ones, never another mod's (a slow job of one mod
    /// does not delay the others). In `Play` a job is due when its result has arrived; in `Deterministic` the call
    /// waits for it. A worker that died without answering settles its job as failed.
    pub fn take_due(&mut self, step: u64, timing: Timing) -> Vec<Due> {
        let mut due = Vec::new();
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
            self.queue.remove(i);
            let late_ticks = u32::try_from(step - ready_step).unwrap_or(u32::MAX);
            due.push(Due { pending, outcome, late_ticks });
        }
        due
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
        jobs.queue.push_back(Queued { pending, receiver });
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
