//! The trip worker thread: runs the trip engine over a [`SnapshotWorld`] and sends back chunks.
//!
//! The main thread starts a pass with [`WorkerMsg::Start`], feeds it sources as Gather B finds them,
//! and polls [`TrafficWorker::try_recv`] for chunks. Both channels are bounded: a main thread that stops
//! applying (a paused game) stops the worker too, and a main thread that never waits uses
//! [`TrafficWorker::try_send`] and keeps what did not fit for its next slice. Cancelling bumps a
//! counter the worker checks between sources and between trips; joining then returns at once.
//!
//! # Cancel and restart
//!
//! Every `Start` carries the value the cancel counter had when the main thread sent it. The worker
//! treats its pass as cancelled as soon as the counter differs from that value. So a `cancel()` issued
//! before a `Start` can never cancel the new pass (the value it carries already includes the cancel),
//! and a `cancel()` issued after the `Start` was sent cancels it even if the worker had not dequeued it
//! yet. A cancelled worker drops its world, sends nothing and ignores `Feed` / `FeedDone` until the next
//! `Start`.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use super::snapshot::{SnapshotWorld, SourceLite, TripBatch, TripChunk, TripPhase};
use super::trip_engine::{TripClock, work_on_full_trips, work_on_re_route_trips};

/// How many messages may wait in each direction.
pub const CHANNEL_DEPTH: usize = 4;

/// The time slice, in milliseconds, a search gets: long enough that a trip runs to its end.
const SLICE_MS: i32 = 10_000;

/// A message to the worker.
#[derive(Debug)]
pub enum WorkerMsg {
    /// Starts a pass over a new batch; any earlier pass is dropped.
    Start(Box<TripBatch>),
    /// More sources of the current pass.
    Feed(Vec<SourceLite>),
    /// No more sources for the current pass.
    FeedDone,
}

/// A message from the worker.
#[derive(Debug)]
pub enum WorkerReply {
    /// Results of some sources of the pass of `epoch`.
    Chunk(Box<TripChunk>),
    /// Every source of the pass was searched.
    PhaseDone { epoch: u64, phase: TripPhase },
    /// The worker panicked; the main thread runs the trip phase itself from now on.
    Failed { epoch: u64, reason: String },
}

/// Why [`TrafficWorker::try_send`] gave a message back.
#[derive(Debug)]
pub enum SendError {
    /// The channel is full; send the message again later.
    Full(WorkerMsg),
    /// The worker is gone (it panicked or was joined).
    Gone(WorkerMsg),
}

/// What travels on the channel to the worker: a [`WorkerMsg`], with the cancel generation a `Start`
/// was sent under.
#[derive(Debug)]
enum Envelope {
    Start {
        batch: Box<TripBatch>,
        generation: u64,
    },
    Feed(Vec<SourceLite>),
    FeedDone,
    /// Makes the worker panic (tests of the main thread's fallback).
    #[cfg(test)]
    Panic,
}

impl Envelope {
    /// The message again, for a send that failed.
    fn into_msg(self) -> WorkerMsg {
        match self {
            Self::Start { batch, .. } => WorkerMsg::Start(batch),
            Self::Feed(sources) => WorkerMsg::Feed(sources),
            Self::FeedDone => WorkerMsg::FeedDone,
            #[cfg(test)]
            Self::Panic => WorkerMsg::FeedDone,
        }
    }
}

/// The main thread's handle on the worker. Dropping it cancels the pass and joins the thread.
pub struct TrafficWorker {
    to_worker: Option<SyncSender<Envelope>>,
    from_worker: Option<Receiver<WorkerReply>>,
    /// Bumped by every cancel; shared with the worker.
    cancel_gen: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for TrafficWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrafficWorker")
            .field("cancel_gen", &self.cancel_gen.load(Ordering::Relaxed))
            .field("running", &self.thread.is_some())
            .finish_non_exhaustive()
    }
}

impl TrafficWorker {
    /// Starts the worker thread.
    pub fn spawn() -> std::io::Result<Self> {
        let (to_worker, worker_rx) = sync_channel(CHANNEL_DEPTH);
        let (worker_tx, from_worker) = sync_channel(CHANNEL_DEPTH);
        let cancel_gen = Arc::new(AtomicU64::new(0));
        let thread = {
            let cancel_gen = Arc::clone(&cancel_gen);
            std::thread::Builder::new()
                .name("sc4-traffic-worker".into())
                .spawn(move || run(&worker_rx, &worker_tx, &cancel_gen))?
        };
        Ok(Self { to_worker: Some(to_worker), from_worker: Some(from_worker), cancel_gen, thread: Some(thread) })
    }

    /// Wraps `msg` for the channel; a `Start` takes the cancel generation of this moment.
    fn envelope(&self, msg: WorkerMsg) -> Envelope {
        match msg {
            WorkerMsg::Start(batch) => Envelope::Start { batch, generation: self.cancel_gen.load(Ordering::Acquire) },
            WorkerMsg::Feed(sources) => Envelope::Feed(sources),
            WorkerMsg::FeedDone => Envelope::FeedDone,
        }
    }

    /// Sends `msg`, waiting while the channel is full; gives it back when the worker is gone.
    pub fn send(&self, msg: WorkerMsg) -> Result<(), WorkerMsg> {
        let Some(tx) = &self.to_worker else { return Err(msg) };
        tx.send(self.envelope(msg)).map_err(|e| e.0.into_msg())
    }

    /// Sends `msg` if the channel has room, without waiting.
    pub fn try_send(&self, msg: WorkerMsg) -> Result<(), SendError> {
        let Some(tx) = &self.to_worker else { return Err(SendError::Gone(msg)) };
        tx.try_send(self.envelope(msg)).map_err(|e| match e {
            TrySendError::Full(m) => SendError::Full(m.into_msg()),
            TrySendError::Disconnected(m) => SendError::Gone(m.into_msg()),
        })
    }

    /// Makes the worker panic on its next message (tests of the fallback to the main thread).
    #[cfg(test)]
    pub(crate) fn inject_panic(&self) {
        if let Some(tx) = &self.to_worker {
            let _ = tx.send(Envelope::Panic);
        }
    }

    /// The next reply, if one is waiting.
    pub fn try_recv(&self) -> Option<WorkerReply> {
        self.from_worker.as_ref()?.try_recv().ok()
    }

    /// Whether the worker thread still runs (it ends after a panic, or once its channels close).
    pub fn is_alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Asks the worker to drop its pass as soon as it can.
    pub fn cancel(&self) {
        self.cancel_gen.fetch_add(1, Ordering::AcqRel);
    }

    /// Cancels, closes the channels and waits for the thread; false when the worker had panicked.
    pub fn join(mut self) -> bool {
        self.stop()
    }

    /// Cancels, closes both channels (the worker can then neither wait for a message nor for room in a
    /// reply) and joins the thread; false when the worker had panicked.
    fn stop(&mut self) -> bool {
        self.cancel();
        self.to_worker = None;
        self.from_worker = None;
        self.thread.take().is_none_or(|t| t.join().is_ok())
    }
}

impl Drop for TrafficWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The pass the worker is running.
struct Pass {
    world: SnapshotWorld,
    epoch: u64,
    phase: TripPhase,
    /// The cancel generation the pass was started under.
    generation: u64,
}

/// The clock of the worker: time is never up until the pass is cancelled.
struct WorkerClock<'a> {
    cancel_gen: &'a AtomicU64,
    generation: u64,
}

impl TripClock for WorkerClock<'_> {
    fn time_up(&mut self) -> bool {
        self.cancel_gen.load(Ordering::Acquire) != self.generation
    }

    fn remaining_ms(&mut self) -> i32 {
        SLICE_MS
    }
}

/// Why the worker leaves its loop.
enum Exit {
    /// The main thread closed a channel.
    Closed,
}

fn run(rx: &Receiver<Envelope>, tx: &SyncSender<WorkerReply>, cancel_gen: &AtomicU64) {
    let mut pass: Option<Pass> = None;
    let mut epoch = 0u64;
    while let Ok(msg) = rx.recv() {
        if let Envelope::Start { batch, .. } = &msg {
            epoch = batch.epoch;
        }
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| handle(msg, &mut pass, tx, cancel_gen)));
        match result {
            Ok(Ok(())) => {}
            Ok(Err(Exit::Closed)) => return,
            Err(payload) => {
                let reason = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "the trip worker panicked".to_string());
                // The main thread may be gone already; nothing is left to tell then.
                let _ = tx.send(WorkerReply::Failed { epoch, reason });
                return;
            }
        }
    }
}

fn handle(
    msg: Envelope,
    pass: &mut Option<Pass>,
    tx: &SyncSender<WorkerReply>,
    cancel_gen: &AtomicU64,
) -> Result<(), Exit> {
    match msg {
        Envelope::Start { batch, generation } => {
            let (epoch, phase) = (batch.epoch, batch.phase);
            *pass = None;
            if cancel_gen.load(Ordering::Acquire) == generation {
                *pass = Some(Pass { world: SnapshotWorld::new(*batch), epoch, phase, generation });
            }
        }
        Envelope::Feed(sources) => {
            let Some(p) = pass.as_mut() else { return Ok(()) };
            let mut clock = WorkerClock { cancel_gen, generation: p.generation };
            for source in sources {
                if !search_source(p, &mut clock, source) {
                    *pass = None;
                    return Ok(());
                }
                if p.world.chunk_full() {
                    let chunk = Box::new(p.world.take_chunk());
                    tx.send(WorkerReply::Chunk(chunk)).map_err(|_| Exit::Closed)?;
                }
            }
        }
        Envelope::FeedDone => {
            let Some(mut p) = pass.take() else { return Ok(()) };
            if cancel_gen.load(Ordering::Acquire) != p.generation {
                return Ok(());
            }
            if let Some(chunk) = p.world.flush_chunk() {
                tx.send(WorkerReply::Chunk(Box::new(chunk))).map_err(|_| Exit::Closed)?;
            }
            tx.send(WorkerReply::PhaseDone { epoch: p.epoch, phase: p.phase }).map_err(|_| Exit::Closed)?;
        }
        #[cfg(test)]
        Envelope::Panic => panic!("trip worker: panic injected by a test"),
    }
    Ok(())
}

/// Runs the trip engine over one source; false when the pass was cancelled before it finished.
fn search_source(p: &mut Pass, clock: &mut WorkerClock<'_>, source: SourceLite) -> bool {
    p.world.load_source(source);
    loop {
        if clock.time_up() {
            return false;
        }
        let done = match p.phase {
            TripPhase::ReRoute => work_on_re_route_trips(&mut p.world, clock),
            TripPhase::Full => work_on_full_trips(&mut p.world, clock),
        };
        if done {
            return true;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::traffic_simulator::snapshot::NetworkMirror;

    fn batch(epoch: u64, phase: TripPhase) -> Box<TripBatch> {
        let mirror = NetworkMirror { cell_shift: 8, ..NetworkMirror::default() };
        Box::new(TripBatch { epoch, phase, mirror: Box::new(mirror), stats: Default::default() })
    }

    fn source(index: u32) -> SourceLite {
        SourceLite { index, ..SourceLite::default() }
    }

    fn recv(w: &TrafficWorker) -> WorkerReply {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(r) = w.try_recv() {
                return r;
            }
            assert!(Instant::now() < end, "no reply from the worker");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn empty_pass_finishes_and_joins() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(7, TripPhase::Full))).unwrap();
        w.send(WorkerMsg::FeedDone).unwrap();
        match recv(&w) {
            WorkerReply::PhaseDone { epoch, phase } => assert_eq!((epoch, phase), (7, TripPhase::Full)),
            other => panic!("unexpected reply {other:?}"),
        }
        assert!(w.join());
    }

    #[test]
    fn sources_come_back_in_a_chunk_before_the_phase_done() {
        for phase in [TripPhase::Full, TripPhase::ReRoute] {
            let w = TrafficWorker::spawn().unwrap();
            w.send(WorkerMsg::Start(batch(3, phase))).unwrap();
            w.send(WorkerMsg::Feed(vec![source(0), source(1)])).unwrap();
            w.send(WorkerMsg::FeedDone).unwrap();
            match recv(&w) {
                WorkerReply::Chunk(c) => {
                    assert_eq!(c.epoch, 3);
                    assert_eq!(c.sources.iter().map(|s| s.source).collect::<Vec<_>>(), [0, 1]);
                }
                other => panic!("unexpected reply {other:?}"),
            }
            assert!(matches!(recv(&w), WorkerReply::PhaseDone { epoch: 3, .. }));
            assert!(w.join());
        }
    }

    #[test]
    fn cancel_then_join_is_fast_even_with_full_reply_channel() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(1, TripPhase::Full))).unwrap();
        // Enough single-source chunks to fill the reply channel; nothing reads the replies.
        let many: Vec<SourceLite> =
            (0..crate::traffic_simulator::snapshot::CHUNK_MAX_SOURCES as u32 * 20).map(source).collect();
        w.send(WorkerMsg::Feed(many)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let t = Instant::now();
        w.cancel();
        assert!(w.join());
        assert!(t.elapsed() < Duration::from_millis(50), "join took {:?}", t.elapsed());
    }

    #[test]
    fn restart_after_cancel_ignores_stale_feed() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(1, TripPhase::Full))).unwrap();
        w.send(WorkerMsg::Feed(vec![source(9)])).unwrap();
        w.cancel();
        w.send(WorkerMsg::Start(batch(2, TripPhase::Full))).unwrap();
        w.send(WorkerMsg::Feed(vec![source(5)])).unwrap();
        w.send(WorkerMsg::FeedDone).unwrap();
        // Anything of the first pass that slipped out before the cancel is skipped by epoch.
        loop {
            match recv(&w) {
                WorkerReply::Chunk(c) if c.epoch == 1 => {}
                WorkerReply::Chunk(c) => {
                    assert_eq!(c.epoch, 2);
                    assert_eq!(c.sources.iter().map(|s| s.source).collect::<Vec<_>>(), [5]);
                }
                WorkerReply::PhaseDone { epoch, .. } => {
                    assert_eq!(epoch, 2);
                    break;
                }
                other => panic!("unexpected reply {other:?}"),
            }
        }
        assert!(w.join());
    }

    /// Behaviour: a pass cancelled before the worker dequeued its `Start` never reports, while the
    /// `Start` sent after the cancel runs.
    /// Why: each `Start` carries the cancel generation it was sent under, so a second `Start` cannot
    /// overwrite what the first one was sent with before the worker reads it.
    #[test]
    fn cancelled_pass_sends_no_phase_done() {
        for _ in 0..200 {
            let w = TrafficWorker::spawn().unwrap();
            w.send(WorkerMsg::Start(batch(1, TripPhase::Full))).unwrap();
            w.cancel();
            w.send(WorkerMsg::FeedDone).unwrap();
            w.send(WorkerMsg::Start(batch(2, TripPhase::ReRoute))).unwrap();
            w.send(WorkerMsg::FeedDone).unwrap();
            assert!(matches!(recv(&w), WorkerReply::PhaseDone { epoch: 2, phase: TripPhase::ReRoute }));
            assert!(w.join());
        }
    }

    /// Behaviour: `try_send` gives a message back as `Full` once the channel holds `CHANNEL_DEPTH`
    /// messages the worker has not taken, and never waits.
    /// Why: the main thread sends from inside a frame; a full channel must not stall it.
    #[test]
    fn try_send_gives_the_message_back_when_full() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(1, TripPhase::Full))).unwrap();
        // Single-source chunks fill the reply channel, so the worker blocks inside the first feed.
        let many = || (0..crate::traffic_simulator::snapshot::CHUNK_MAX_SOURCES as u32 * 20).map(source).collect();
        w.send(WorkerMsg::Feed(many())).unwrap();
        let t = Instant::now();
        let mut full = false;
        for _ in 0..(CHANNEL_DEPTH + 2) {
            match w.try_send(WorkerMsg::Feed(Vec::new())) {
                Ok(()) => {}
                Err(SendError::Full(WorkerMsg::Feed(_))) => {
                    full = true;
                    break;
                }
                Err(other) => panic!("unexpected {other:?}"),
            }
        }
        assert!(full, "the channel never filled");
        assert!(t.elapsed() < Duration::from_millis(50), "try_send waited {:?}", t.elapsed());
        assert!(w.join());
    }

    /// Behaviour: a panic inside the worker comes back as `Failed`, after which the worker is gone and
    /// sends are refused.
    /// Why: the main thread falls back to the in-thread trip phase when the worker fails.
    #[test]
    fn a_panic_reports_failed_and_closes_the_worker() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(4, TripPhase::Full))).unwrap();
        w.inject_panic();
        match recv(&w) {
            WorkerReply::Failed { epoch, reason } => {
                assert_eq!(epoch, 4);
                assert!(reason.contains("panic injected"), "{reason}");
            }
            other => panic!("unexpected reply {other:?}"),
        }
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match w.try_send(WorkerMsg::FeedDone) {
                Err(SendError::Gone(_)) => break,
                _ => assert!(Instant::now() < end, "the dead worker still takes messages"),
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(w.join(), "the panic was caught inside the thread");
    }

    /// Behaviour: dropping the handle in the middle of a pass returns quickly.
    /// Why: the simulator drops its worker on shutdown and load; the frame must not wait for the pass.
    #[test]
    fn dropping_mid_pass_joins_quickly() {
        let w = TrafficWorker::spawn().unwrap();
        w.send(WorkerMsg::Start(batch(1, TripPhase::Full))).unwrap();
        let many: Vec<SourceLite> =
            (0..crate::traffic_simulator::snapshot::CHUNK_MAX_SOURCES as u32 * 20).map(source).collect();
        w.send(WorkerMsg::Feed(many)).unwrap();
        let t = Instant::now();
        drop(w);
        assert!(t.elapsed() < Duration::from_millis(100), "drop took {:?}", t.elapsed());
    }
}
