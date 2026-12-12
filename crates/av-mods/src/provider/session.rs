//! The provider factory, the session that owns one provider instance, and its state machine.
//!
//! ```text
//! Unopened --Open/Ready--> NeedsBaseline --Begin, Page* (each acked in order), Seal (digest equal)--> Idle
//! Idle --Begin..Seal--> Idle (acked = target)        a refused update --> NeedsBaseline (re-open, one baseline)
//! Idle --Solve--> Results --> Idle                   --Pending--> Idle with a pending solve (resume or cancel)
//! any trap, quota breach, malformed or empty reply, fuel or watchdog --> Faulted (instance dropped)
//! Faulted --rebuild--> Unopened                      Close --> Closed
//! ```
//!
//! The session is `Send`. It holds no `Mods`, no site session and no `Rc`; it never calls back into the game thread.
//! A pending solve stays in the session with its cursor until the owner resumes or cancels it, so a full queue holds a
//! required request instead of dropping it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use avenue_mod_api::provider::schema::{
    BeginRecord, CancelRecord, CloseRecord, ContinueRecord, ENVELOPE_VERSION, Envelope, FUEL_PER_CALL, FUEL_PER_SOLVE,
    MAX_CONTINUATIONS, MAX_FRAME, MAX_PATH_EDGES, MAX_REQUESTS, OpenRecord, PageRecord, ProviderDecl, ProviderReply,
    ReadyRecord, ReplyBody, RequestBody, ResultKind, RouteRequest, RouteResult, SealRecord, SolveRecord, write_frame,
};

use super::engine::{ProviderEngine, ProviderModule};
use super::instance::{CallFault, MAX_REPLY_BYTES, ProviderInstance};
use super::transport::{Expect, read_reply};
use crate::id::ModId;
use crate::runtime::Mods;
use crate::runtime::limits::{EPOCH_DEADLINE_TICKS, MEMORY_LIMIT};

/// The fuel `mod_register` of a provider instance may burn.
pub(super) const REGISTER_FUEL: u64 = FUEL_PER_CALL;

/// The most cancelled sequences a session remembers, to sort a late reply into a stale one.
const CANCELLED_KEPT: usize = 64;

/// Session generations: one process-wide counter, so a generation is never reused, even after a reload.
static GENERATIONS: AtomicU64 = AtomicU64::new(1);

/// Why a provider was refused or a session stopped. Not on the wire: the host's own diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProviderFault {
    /// The module could not be compiled, instantiated or registered.
    #[error("the provider did not start: {0}")]
    Start(String),
    /// The module does not speak ABI v2 with a full 64 KiB inbox (`ProviderNeedsAbiV2`).
    #[error("a provider needs ABI v2 with a 64 KiB inbox; the module speaks revision {found}")]
    NeedsAbiV2 { found: u32 },
    /// The manifest names the provider but the module never declared it (`DECLARE_PROVIDER`).
    #[error("the module does not declare a provider for {slot}@{major}")]
    NotDeclared { slot: String, major: u16 },
    /// The declared workspace and the projection do not fit the store (`ProviderAdmission`).
    #[error("the provider needs {needed} bytes and the store has {available}")]
    AdmissionRefused { needed: u64, available: u64 },
    /// A reply broke the envelope rules.
    #[error("the {op} reply is malformed: {why}")]
    Malformed { op: &'static str, why: &'static str },
    /// A required operation got no reply.
    #[error("the {op} request got no reply")]
    EmptyReply { op: &'static str },
    /// The solver called a host import a provider may not use.
    #[error("{0} is not allowed in a provider")]
    ForbiddenImport(String),
    /// The guest trapped.
    #[error("the provider trapped: {0}")]
    Trap(String),
    /// A call, or the solve it belongs to, ran out of fuel.
    #[error("the {op} call ran out of fuel")]
    Fuel { op: &'static str },
    /// The play watchdog cut a call.
    #[error("the provider call passed its wall deadline")]
    Watchdog,
    /// A solve asked for more continuation calls than allowed.
    #[error("the solve needed more than {MAX_CONTINUATIONS} continuations")]
    TooManyContinuations,
    /// A reply or a request names a revision, sequence or generation that is no longer current.
    #[error("stale: expected {expected}, got {got}")]
    Stale { expected: u64, got: u64 },
    /// The guest refused the operation with an error code.
    #[error("the provider refused operation {op:#06x} with code {code}")]
    GuestError { code: u16, op: u16 },
    /// The seal's acknowledged digest is not the host's.
    #[error("the provider sealed digest {got:#x}, the host {expected:#x}")]
    DigestMismatch { expected: u64, got: u64 },
    /// The owner package was reloaded or disabled since the factory was made.
    #[error("the provider's package changed since it was opened")]
    StaleOwner,
    /// The host asked for something the session's state does not allow.
    #[error("{op} is not allowed now: {why}")]
    WrongState { op: &'static str, why: &'static str },
}

/// The effective limits of a provider session (contract section 6, "Initial operating envelope").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderLimits {
    pub fuel_per_call: u64,
    pub fuel_per_solve: u64,
    pub continuations: u16,
    /// The play epoch deadline of one call, in ticks; a deterministic run has none.
    pub deadline_ticks: u64,
    /// The memory the store may hold, at most the wasm store limit.
    pub store_bytes: usize,
}

impl Default for ProviderLimits {
    fn default() -> Self {
        ProviderLimits {
            fuel_per_call: FUEL_PER_CALL,
            fuel_per_solve: FUEL_PER_SOLVE,
            continuations: MAX_CONTINUATIONS,
            deadline_ticks: EPOCH_DEADLINE_TICKS,
            store_bytes: MEMORY_LIMIT,
        }
    }
}

/// What a cached provider instance belongs to: the owner package's load (slot and generation), the module bytes, the
/// city generation and the system. Any change means a new instance from committed state.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProviderCacheKey {
    pub owner: ModId,
    pub load_slot: u32,
    pub load_generation: u32,
    pub module: [u8; 32],
    pub city: u64,
    pub system: u32,
}

/// What a session counted. Bytes in go to the guest, bytes out come from it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderStats {
    pub instantiations: u32,
    pub calls: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub fuel: u64,
    pub traps: u32,
    pub stale_replies: u64,
    pub rebuilds: u32,
    pub pages: u64,
    pub delegated: u64,
    pub results: u64,
}

/// What the diagnostics show of a session: the selected provider, its state, the acknowledged revision and the
/// sequence of the seal that activated it, the last refusal, and the guest's log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDiagnostics {
    pub owner: ModId,
    pub slot: String,
    pub major: u16,
    pub system: u32,
    pub city: u64,
    pub generation: u64,
    pub state: &'static str,
    pub revision: Option<(u64, u64)>,
    pub activated_at: Option<u64>,
    pub last_fault: Option<ProviderFault>,
    pub log: Vec<String>,
}

/// The outcome of a solve call: every result, or explicit progress the owner resumes later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solve {
    Done,
    Pending { sequence: u64, cursor: u32 },
}

/// The provider declaration of `slot@major` among what a module declared.
///
/// # Errors
/// [`ProviderFault::NotDeclared`] when there is none: a module whose manifest has `[[providers]]` must declare it.
pub fn check_declared<'a>(
    slot: &str,
    major: u16,
    declared: &'a [ProviderDecl],
) -> Result<&'a ProviderDecl, ProviderFault> {
    declared
        .iter()
        .find(|decl| decl.slot == slot && decl.major == major)
        .ok_or_else(|| ProviderFault::NotDeclared { slot: slot.to_owned(), major })
}

/// What the game thread hands the owner of the provider instance. `Send`; it opens sessions on the owner's thread.
pub struct ProviderFactory {
    module: ProviderModule,
    owner: ModId,
    load: (u32, u32),
    slot: String,
    major: u16,
    system: u32,
    decl: ProviderDecl,
    limits: ProviderLimits,
}

impl ProviderFactory {
    /// Compiles `wasm` with `engine`, instantiates it once to read what it declares, and keeps it for `slot@major`
    /// (the game system `system`) of `owner`'s load `load` (slot, generation).
    ///
    /// # Errors
    /// [`ProviderFault::Start`], [`ProviderFault::NeedsAbiV2`] or [`ProviderFault::ForbiddenImport`] from the
    /// preflight instance; [`ProviderFault::NotDeclared`] without a matching declaration;
    /// [`ProviderFault::AdmissionRefused`] when the declared workspace alone does not fit the store.
    #[allow(clippy::too_many_arguments, reason = "the identity of a provider has these parts")]
    pub fn from_wasm(
        engine: &Arc<ProviderEngine>,
        wasm: &[u8],
        owner: ModId,
        load: (u32, u32),
        slot: &str,
        major: u16,
        system: u32,
        limits: ProviderLimits,
    ) -> Result<ProviderFactory, ProviderFault> {
        let module = engine.compile(wasm)?;
        let preflight = ProviderInstance::open(&module, limits.store_bytes)?;
        let decl = check_declared(slot, major, preflight.declared())?.clone();
        let factory = ProviderFactory { module, owner, load, slot: slot.to_owned(), major, system, decl, limits };
        factory.admit(0)?;
        Ok(factory)
    }

    /// The cache key of this provider in city generation `city`.
    #[must_use]
    pub fn cache_key(&self, city: u64) -> ProviderCacheKey {
        ProviderCacheKey {
            owner: self.owner.clone(),
            load_slot: self.load.0,
            load_generation: self.load.1,
            module: self.module.digest,
            city,
            system: self.system,
        }
    }

    /// What the module declared for its slot.
    #[must_use]
    pub fn declaration(&self) -> &ProviderDecl {
        &self.decl
    }

    /// Whether the declared workspace and a projection of `projection_bytes` fit the store.
    ///
    /// # Errors
    /// [`ProviderFault::AdmissionRefused`] with the needed and available bytes.
    pub fn admit(&self, projection_bytes: u64) -> Result<(), ProviderFault> {
        let needed = u64::from(self.decl.workspace_bytes).saturating_add(projection_bytes);
        let available = u64::try_from(self.limits.store_bytes.min(MEMORY_LIMIT)).unwrap_or(u64::MAX);
        if needed > available { Err(ProviderFault::AdmissionRefused { needed, available }) } else { Ok(()) }
    }

    /// Whether the owner's load this factory was made from is still the one `mods` holds: false after a live
    /// reload, a disable or an unload, whose new load has another key.
    #[must_use]
    pub fn is_current(&self, mods: &Mods) -> bool {
        mods.key_of(self.owner.as_str()).is_some_and(|key| (key.slot(), key.generation()) == self.load)
    }

    /// A session with a fresh instance for city generation `city`, unless the owner changed in `mods`.
    ///
    /// # Errors
    /// [`ProviderFault::StaleOwner`] after a reload or disable; otherwise as [`ProviderFactory::open`].
    pub fn open_current(&self, mods: &Mods, city: u64) -> Result<ProviderSession, ProviderFault> {
        if !self.is_current(mods) {
            return Err(ProviderFault::StaleOwner);
        }
        self.open(city)
    }

    /// A session with a fresh instance for city generation `city`, on the calling (owner) thread.
    ///
    /// # Errors
    /// What instantiating and registering the module refuses.
    pub fn open(&self, city: u64) -> Result<ProviderSession, ProviderFault> {
        let mut session = ProviderSession {
            module: self.module.clone(),
            limits: self.limits,
            owner: self.owner.clone(),
            slot: self.slot.clone(),
            major: self.major,
            system: self.system,
            key: self.cache_key(city),
            inst: None,
            phase: Phase::Unopened,
            city,
            generation: 0,
            first_generation: u64::MAX,
            sequence: 0,
            tick: 0,
            acked: None,
            activated_at: None,
            pending: None,
            cancelled: VecDeque::new(),
            frame: Vec::with_capacity(MAX_FRAME),
            reply: Vec::new(),
            stats: ProviderStats::default(),
            last_fault: None,
            log: VecDeque::new(),
        };
        session.instantiate()?;
        Ok(session)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Unopened,
    NeedsBaseline,
    Idle,
    Faulted,
    Closed,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Unopened => "unopened",
            Phase::NeedsBaseline => "needs-baseline",
            Phase::Idle => "idle",
            Phase::Faulted => "faulted",
            Phase::Closed => "closed",
        }
    }
}

/// A solve waiting for its next `Continue`.
struct Pending {
    sequence: u64,
    cursor: u32,
    revision: (u64, u64),
    requests: Vec<RouteRequest>,
    continuations: u16,
    fuel: u64,
}

/// One provider instance and everything the host keeps about it.
pub struct ProviderSession {
    module: ProviderModule,
    limits: ProviderLimits,
    owner: ModId,
    slot: String,
    major: u16,
    system: u32,
    key: ProviderCacheKey,
    inst: Option<ProviderInstance>,
    phase: Phase,
    city: u64,
    generation: u64,
    /// The first generation this session used: an echo inside `first_generation..generation` is stale.
    first_generation: u64,
    sequence: u64,
    tick: u64,
    acked: Option<(u64, u64)>,
    activated_at: Option<u64>,
    pending: Option<Pending>,
    cancelled: VecDeque<u64>,
    /// The request frame, reused: at most [`MAX_FRAME`] bytes.
    frame: Vec<u8>,
    /// The copied reply, reused: at most sixteen frames.
    reply: Vec<u8>,
    stats: ProviderStats,
    last_fault: Option<ProviderFault>,
    log: VecDeque<String>,
}

/// How a session takes a failed exchange.
enum Failure {
    /// A transport fault: the instance is closed.
    Fatal(ProviderFault),
    /// Not fatal: a stale reply (counted) or a guest error code (the caller decides).
    Soft(ProviderFault),
}

impl ProviderSession {
    fn instantiate(&mut self) -> Result<(), ProviderFault> {
        let mut inst = ProviderInstance::open(&self.module, self.limits.store_bytes)?;
        inst.set_deadline(self.limits.deadline_ticks);
        self.inst = Some(inst);
        self.stats.instantiations += 1;
        Ok(())
    }

    /// The cache key this session's instance belongs to.
    #[must_use]
    pub fn cache_key(&self) -> &ProviderCacheKey {
        &self.key
    }

    /// What the session counted.
    #[must_use]
    pub fn stats(&self) -> &ProviderStats {
        &self.stats
    }

    /// Whether the session still holds a live instance.
    #[must_use]
    pub fn has_instance(&self) -> bool {
        self.inst.is_some()
    }

    /// Whether a fault closed the instance; only [`ProviderSession::rebuild`] leaves this state.
    #[must_use]
    pub fn is_faulted(&self) -> bool {
        self.phase == Phase::Faulted
    }

    /// The state's name, for diagnostics.
    #[must_use]
    pub fn state(&self) -> &'static str {
        self.phase.name()
    }

    /// The revision the guest acknowledged last.
    #[must_use]
    pub fn revision(&self) -> Option<(u64, u64)> {
        self.acked
    }

    /// The sequence and cursor of the solve waiting for a `Continue`.
    #[must_use]
    pub fn pending(&self) -> Option<(u64, u32)> {
        self.pending.as_ref().map(|pending| (pending.sequence, pending.cursor))
    }

    /// The authoritative simulation step the next frames carry.
    pub fn set_tick(&mut self, tick: u64) {
        self.tick = tick;
    }

    /// The selected provider, its state, revision, activation boundary, last refusal and log.
    #[must_use]
    pub fn diagnostics(&self) -> ProviderDiagnostics {
        ProviderDiagnostics {
            owner: self.owner.clone(),
            slot: self.slot.clone(),
            major: self.major,
            system: self.system,
            city: self.city,
            generation: self.generation,
            state: self.phase.name(),
            revision: self.acked,
            activated_at: self.activated_at,
            last_fault: self.last_fault.clone(),
            log: self.log.iter().cloned().collect(),
        }
    }

    /// Closes the instance for `fault` and answers it.
    fn fault(&mut self, fault: ProviderFault) -> ProviderFault {
        if let Some(mut inst) = self.inst.take() {
            self.log.extend(inst.take_log());
        }
        self.phase = Phase::Faulted;
        self.pending = None;
        self.acked = None;
        self.stats.traps += 1;
        self.last_fault = Some(fault.clone());
        fault
    }

    fn refuse(&mut self, fault: ProviderFault) -> ProviderFault {
        self.last_fault = Some(fault.clone());
        fault
    }

    /// A fresh instance after a fault, a reload of the same package or an execution move: the only way out of
    /// `Faulted`. The session must be opened again and given a baseline.
    ///
    /// # Errors
    /// What instantiating the module refuses.
    pub fn rebuild(&mut self) -> Result<(), ProviderFault> {
        if self.phase == Phase::Closed {
            return Err(ProviderFault::WrongState { op: "rebuild", why: "the session is closed" });
        }
        self.inst = None;
        self.instantiate()?;
        self.stats.rebuilds += 1;
        self.phase = Phase::Unopened;
        self.acked = None;
        self.activated_at = None;
        self.pending = None;
        Ok(())
    }

    fn check_open(&self, op: &'static str) -> Result<(), ProviderFault> {
        match self.phase {
            Phase::Faulted => Err(ProviderFault::WrongState { op, why: "the instance faulted; rebuild it" }),
            Phase::Closed => Err(ProviderFault::WrongState { op, why: "the session is closed" }),
            _ if self.inst.is_none() => Err(ProviderFault::WrongState { op, why: "there is no instance" }),
            _ => Ok(()),
        }
    }

    /// One request frame to the guest and its reply, validated whole, each frame's body given to `each`. With no
    /// `replies` the request is a notice: the reply is not read.
    fn exchange(
        &mut self,
        body: &RequestBody,
        revision: (u64, u64),
        replies: &'static [ProviderReply],
        fuel: u64,
        mut each: impl FnMut(&Envelope, ReplyBody) -> Result<(), ProviderFault>,
    ) -> Result<u64, Failure> {
        let op = body.op();
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or(Failure::Fatal(ProviderFault::WrongState { op: op.name(), why: "the sequence is exhausted" }))?;
        self.sequence = sequence;
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: op.tag(),
            flags: 0,
            city: self.city,
            generation: self.generation,
            sequence,
            graph: revision.0,
            inputs: revision.1,
            tick: self.tick,
            part: 0,
            count: 1,
            payload_len: 0,
        };
        self.frame.clear();
        if write_frame(header, &Payload(body), &mut self.frame).is_err() {
            return Err(Failure::Soft(ProviderFault::WrongState { op: op.name(), why: "the request is over a frame" }));
        }
        let Some(inst) = self.inst.as_mut() else {
            return Err(Failure::Soft(ProviderFault::WrongState { op: op.name(), why: "there is no instance" }));
        };
        if self.reply.capacity() == 0 {
            self.reply.reserve_exact(MAX_REPLY_BYTES);
        }
        self.stats.calls += 1;
        self.stats.bytes_in += self.frame.len() as u64;
        let called = inst.call(&self.frame, fuel, &mut self.reply);
        self.log.extend(inst.take_log());
        while self.log.len() > crate::runtime::limits::LOG_LINES {
            self.log.pop_front();
        }
        let used = match called {
            Ok(used) => used,
            Err((fault, used)) => {
                self.stats.fuel += used;
                return Err(Failure::Fatal(match fault {
                    CallFault::Fuel => ProviderFault::Fuel { op: op.name() },
                    CallFault::Watchdog => ProviderFault::Watchdog,
                    CallFault::Forbidden(name) => ProviderFault::ForbiddenImport(name.to_owned()),
                    CallFault::Trap(text) => ProviderFault::Trap(text),
                    CallFault::Reply(why) => ProviderFault::Malformed { op: op.name(), why },
                }));
            }
        };
        self.stats.fuel += used;
        self.stats.bytes_out += self.reply.len() as u64;
        if replies.is_empty() {
            // A notice no reply answers (`Cancel`): whatever the guest wrote back is not read.
            return Ok(used);
        }
        if self.reply.is_empty() {
            return Err(Failure::Fatal(ProviderFault::EmptyReply { op: op.name() }));
        }
        let expect = Expect {
            request: op,
            replies,
            city: self.city,
            generation: self.generation,
            sequence,
            graph: revision.0,
            inputs: revision.1,
            part: 0,
        };
        let (first_generation, generation) = (self.first_generation, self.generation);
        let cancelled = &self.cancelled;
        let stale = |envelope: &Envelope| {
            if envelope.city == self.city && (first_generation..generation).contains(&envelope.generation) {
                return Some(ProviderFault::Stale { expected: generation, got: envelope.generation });
            }
            if envelope.generation == generation && cancelled.contains(&envelope.sequence) {
                return Some(ProviderFault::Stale { expected: sequence, got: envelope.sequence });
            }
            None
        };
        let mut guest_error = None;
        let read = read_reply(&self.reply, &expect, stale, |envelope, body| match body {
            ReplyBody::Error(error) => {
                guest_error = Some(ProviderFault::GuestError { code: error.code, op: error.op });
                Ok(())
            }
            body => each(envelope, body),
        });
        match read {
            Ok(()) => match guest_error {
                Some(error) => Err(Failure::Soft(error)),
                None => Ok(used),
            },
            Err(stale @ ProviderFault::Stale { .. }) => {
                self.stats.stale_replies += 1;
                Err(Failure::Soft(stale))
            }
            Err(fault) => Err(Failure::Fatal(fault)),
        }
    }

    /// Takes a failed exchange: a fatal one closes the instance.
    fn failed(&mut self, failure: Failure) -> ProviderFault {
        match failure {
            Failure::Fatal(fault) => self.fault(fault),
            Failure::Soft(fault) => self.refuse(fault),
        }
    }

    /// Sends `Open` under a fresh generation and requires a matching `Ready`. Opening again (after a refused
    /// update) retires the previous generation: its late replies are stale. A baseline must follow.
    ///
    /// # Errors
    /// [`ProviderFault::WrongState`] on a faulted or closed session; a guest refusal closes the instance.
    pub fn open(&mut self, record: &OpenRecord) -> Result<ReadyRecord, ProviderFault> {
        self.check_open("open")?;
        self.generation = GENERATIONS.fetch_add(1, Ordering::Relaxed);
        self.first_generation = self.first_generation.min(self.generation);
        self.pending = None;
        self.acked = None;
        let mut ready = None;
        let body = RequestBody::Open(record.clone());
        let fuel = self.limits.fuel_per_call;
        let result = self.exchange(&body, (0, 0), &[ProviderReply::Ready], fuel, |_, body| {
            if let ReplyBody::Ready(record) = body {
                ready = Some(record);
            }
            Ok(())
        });
        if let Err(failure) = result {
            // A provider that refuses to open for its slot cannot serve it: close the instance either way.
            let fault = match failure {
                Failure::Fatal(fault) | Failure::Soft(fault) => fault,
            };
            return Err(self.fault(fault));
        }
        let Some(ready) = ready else {
            return Err(self.fault(ProviderFault::EmptyReply { op: "open" }));
        };
        if ready.system != record.system {
            return Err(self.fault(ProviderFault::Malformed { op: "open", why: "the ready names another system" }));
        }
        if ready.columns & !record.columns != 0 {
            return Err(
                self.fault(ProviderFault::Malformed { op: "open", why: "the ready accepts columns not offered" })
            );
        }
        self.phase = Phase::NeedsBaseline;
        Ok(ready)
    }

    /// Publishes one update: `Begin`, every page in order (each acknowledged with its index), then `Seal`, whose
    /// acknowledged digest must be the host's. The new revision is active only after that.
    ///
    /// # Errors
    /// A guest refusal or a digest mismatch leaves the session needing a baseline; a transport fault closes it.
    pub fn publish(
        &mut self,
        begin: &BeginRecord,
        pages: &mut dyn Iterator<Item = PageRecord>,
        seal: &SealRecord,
    ) -> Result<(), ProviderFault> {
        self.check_open("publish")?;
        match self.phase {
            Phase::Unopened => return Err(ProviderFault::WrongState { op: "publish", why: "the session is not open" }),
            Phase::NeedsBaseline if !begin.baseline => {
                return Err(ProviderFault::WrongState { op: "publish", why: "a delta needs a baseline first" });
            }
            Phase::Idle if !begin.baseline && self.acked != Some((begin.base_graph, begin.base_inputs)) => {
                return Err(ProviderFault::WrongState { op: "publish", why: "the delta's base is not acknowledged" });
            }
            _ => {}
        }
        if self.pending.is_some() {
            return Err(ProviderFault::WrongState { op: "publish", why: "a solve is pending; cancel it first" });
        }
        let target = (begin.target_graph, begin.target_inputs);
        let fuel = self.limits.fuel_per_call;
        if let Err(failure) =
            self.exchange(&RequestBody::Begin(begin.clone()), target, &[ProviderReply::Ack], fuel, |_, _| Ok(()))
        {
            return Err(self.update_failed(failure));
        }
        let mut sent = 0u32;
        for page in pages {
            if sent >= begin.pages {
                self.phase = Phase::NeedsBaseline;
                return Err(self.refuse(ProviderFault::WrongState { op: "page", why: "more pages than announced" }));
            }
            let index = sent;
            let acked =
                self.exchange(&RequestBody::Page(page), target, &[ProviderReply::Ack], fuel, |_, body| match body {
                    ReplyBody::Ack(ack) if ack.part == index && ack.digest == 0 => Ok(()),
                    _ => Err(ProviderFault::Malformed { op: "page", why: "the ack names another page" }),
                });
            if let Err(failure) = acked {
                return Err(self.update_failed(failure));
            }
            self.stats.pages += 1;
            sent += 1;
        }
        if sent != begin.pages {
            self.phase = Phase::NeedsBaseline;
            return Err(self.refuse(ProviderFault::WrongState { op: "seal", why: "fewer pages than announced" }));
        }
        let mut sealed = 0;
        let body = RequestBody::Seal(seal.clone());
        if let Err(failure) = self.exchange(&body, target, &[ProviderReply::Ack], fuel, |_, body| {
            if let ReplyBody::Ack(ack) = body {
                sealed = ack.digest;
            }
            Ok(())
        }) {
            return Err(self.update_failed(failure));
        }
        if sealed != seal.digest {
            self.phase = Phase::NeedsBaseline;
            self.acked = None;
            return Err(self.refuse(ProviderFault::DigestMismatch { expected: seal.digest, got: sealed }));
        }
        self.acked = Some(target);
        self.activated_at = Some(self.sequence);
        self.phase = Phase::Idle;
        Ok(())
    }

    /// A failed step of an update: a guest refusal or a stale reply needs a baseline; a transport fault closes.
    fn update_failed(&mut self, failure: Failure) -> ProviderFault {
        if let Failure::Soft(_) = &failure {
            self.phase = Phase::NeedsBaseline;
            self.acked = None;
        }
        self.failed(failure)
    }

    /// Asks for routes for `requests` against the acknowledged revision `revision`. `Done` appends exactly one
    /// result per request, in request order, to `out`; `Pending` keeps the solve in the session until
    /// [`ProviderSession::resume`] or [`ProviderSession::cancel`].
    ///
    /// # Errors
    /// [`ProviderFault::Stale`] for a revision the guest has not acknowledged, [`ProviderFault::WrongState`] for a
    /// session that cannot solve; a malformed, empty or over-quota reply closes the instance.
    pub fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<Solve, ProviderFault> {
        self.check_open("solve")?;
        if self.phase != Phase::Idle {
            return Err(ProviderFault::WrongState { op: "solve", why: "no acknowledged revision" });
        }
        if self.pending.is_some() {
            return Err(ProviderFault::WrongState { op: "solve", why: "one solve is already in flight" });
        }
        if let Some(acked) = self.acked
            && acked != revision
        {
            let (expected, got) = if acked.0 == revision.0 { (acked.1, revision.1) } else { (acked.0, revision.0) };
            return Err(self.refuse(ProviderFault::Stale { expected, got }));
        }
        if requests.len() > MAX_REQUESTS {
            return Err(ProviderFault::WrongState { op: "solve", why: "more than 32 requests" });
        }
        let pending =
            Pending { sequence: 0, cursor: 0, revision, requests: requests.to_vec(), continuations: 0, fuel: 0 };
        let body = RequestBody::Solve(SolveRecord { requests: requests.to_vec() });
        self.step(&body, pending, out)
    }

    /// Sends the `Continue` of the pending solve.
    ///
    /// # Errors
    /// As [`ProviderSession::solve`]; [`ProviderFault::TooManyContinuations`] when the solve stays pending past the
    /// continuation cap, and [`ProviderFault::Fuel`] when it passes the per-solve fuel.
    pub fn resume(&mut self, out: &mut Vec<RouteResult>) -> Result<Solve, ProviderFault> {
        self.check_open("continue")?;
        let Some(mut pending) = self.pending.take() else {
            return Err(ProviderFault::WrongState { op: "continue", why: "no solve is pending" });
        };
        pending.continuations += 1;
        let allowance = self.limits.fuel_per_solve.saturating_sub(pending.fuel);
        let body = RequestBody::Continue(ContinueRecord { cursor: pending.cursor, allowance });
        self.step(&body, pending, out)
    }

    /// [`ProviderSession::solve`] then every `Continue` until the solve is done.
    ///
    /// # Errors
    /// As [`ProviderSession::solve`] and [`ProviderSession::resume`].
    pub fn solve_all(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), ProviderFault> {
        let mut progress = self.solve(revision, requests, out)?;
        while let Solve::Pending { .. } = progress {
            progress = self.resume(out)?;
        }
        Ok(())
    }

    fn step(
        &mut self,
        body: &RequestBody,
        mut pending: Pending,
        out: &mut Vec<RouteResult>,
    ) -> Result<Solve, ProviderFault> {
        let op = body.op().name();
        let left = self.limits.fuel_per_solve.saturating_sub(pending.fuel);
        if left == 0 {
            return Err(self.fault(ProviderFault::Fuel { op }));
        }
        let fuel = self.limits.fuel_per_call.min(left);
        let mut results = Vec::new();
        let mut progress = None;
        let requests = std::mem::take(&mut pending.requests);
        let exchanged = self.exchange(
            body,
            pending.revision,
            &[ProviderReply::Results, ProviderReply::Pending],
            fuel,
            |_, body| match body {
                ReplyBody::Results(record) if progress.is_none() => {
                    results.extend(record.results);
                    Ok(())
                }
                ReplyBody::Pending(record) if results.is_empty() && progress.is_none() => {
                    progress = Some(record.cursor);
                    Ok(())
                }
                _ => Err(ProviderFault::Malformed { op, why: "a reply mixes results and progress" }),
            },
        );
        pending.requests = requests;
        let used = match exchanged {
            Ok(used) => used,
            Err(Failure::Soft(fault @ ProviderFault::Stale { .. })) => return Err(self.refuse(fault)),
            Err(failure) => {
                // A guest error code in a solve is a provider failure, not a delegation: close the instance.
                let fault = match failure {
                    Failure::Fatal(fault) | Failure::Soft(fault) => fault,
                };
                return Err(self.fault(fault));
            }
        };
        pending.fuel = pending.fuel.saturating_add(used);
        pending.sequence = self.sequence;
        if let Some(cursor) = progress {
            if pending.continuations > 0 && cursor <= pending.cursor {
                return Err(self.fault(ProviderFault::Malformed { op, why: "the cursor did not advance" }));
            }
            if pending.continuations >= self.limits.continuations {
                return Err(self.fault(ProviderFault::TooManyContinuations));
            }
            pending.cursor = cursor;
            let sequence = pending.sequence;
            self.pending = Some(pending);
            return Ok(Solve::Pending { sequence, cursor });
        }
        match assemble(&pending.requests, results) {
            Ok(assembled) => {
                self.stats.results += assembled.len() as u64;
                self.stats.delegated +=
                    assembled.iter().filter(|result| result.kind == ResultKind::Delegate).count() as u64;
                out.extend(assembled);
                Ok(Solve::Done)
            }
            Err(why) => Err(self.fault(ProviderFault::Malformed { op, why })),
        }
    }

    /// Drops the pending solve of `sequence` at once (a late reply echoing it is stale), then sends the guest one
    /// `Cancel` naming it, so the guest can drop the solve's staged work. The guest answers nothing; the host's
    /// invalidation holds whatever it does. A guest that traps or runs out of fuel on the notice faults the session.
    pub fn cancel(&mut self, sequence: u64) {
        if self.pending.as_ref().is_some_and(|pending| pending.sequence == sequence) {
            self.pending = None;
        }
        if self.cancelled.len() == CANCELLED_KEPT {
            self.cancelled.pop_front();
        }
        self.cancelled.push_back(sequence);
        if self.check_open("cancel").is_ok() {
            let fuel = self.limits.fuel_per_call;
            let revision = self.acked.unwrap_or((0, 0));
            let body = RequestBody::Cancel(CancelRecord { target_sequence: sequence });
            if let Err(failure) = self.exchange(&body, revision, &[], fuel, |_, _| Ok(())) {
                let _ = self.failed(failure);
            }
        }
    }

    /// Closes the session: a `Close` the guest may answer, then the instance is dropped either way. Answers what the
    /// session counted.
    #[must_use]
    pub fn close(mut self) -> ProviderStats {
        if self.check_open("close").is_ok() {
            let fuel = self.limits.fuel_per_call;
            let revision = self.acked.unwrap_or((0, 0));
            // Host invalidation takes effect whatever the guest answers.
            let _ =
                self.exchange(&RequestBody::Close(CloseRecord {}), revision, &[ProviderReply::Closed], fuel, |_, _| {
                    Ok(())
                });
        }
        self.inst = None;
        self.phase = Phase::Closed;
        self.stats
    }
}

/// A request payload as a wire value, so [`write_frame`] can size it.
struct Payload<'a>(&'a RequestBody);

impl avenue_mod_api::wire::Wire for Payload<'_> {
    fn encode(&self, out: &mut Vec<u8>) {
        self.0.encode_payload(out);
    }
    fn decode(_input: &mut &[u8]) -> Result<Self, avenue_mod_api::wire::WireError> {
        Err(avenue_mod_api::wire::WireError::Truncated)
    }
}

/// The results of a solve, one per request in request order. A long path may come as consecutive `Path` entries of
/// the same request (one per reply page), which are joined; nothing else may repeat a request.
fn assemble(requests: &[RouteRequest], entries: Vec<RouteResult>) -> Result<Vec<RouteResult>, &'static str> {
    let mut results: Vec<RouteResult> = Vec::with_capacity(requests.len());
    for entry in entries {
        if entry.kind != ResultKind::Path && !entry.edges.is_empty() {
            return Err("a result that is not a path carries edges");
        }
        if let Some(last) = results.last_mut()
            && last.request == entry.request
        {
            if last.kind != ResultKind::Path || entry.kind != ResultKind::Path {
                return Err("a request is answered twice");
            }
            last.edges.extend(entry.edges);
        } else {
            let Some(request) = requests.get(results.len()) else {
                return Err("an answer names no request");
            };
            if request.id != entry.request {
                return Err("the answers are out of request order");
            }
            results.push(entry);
        }
        let (last, request) = (results.len() - 1, &requests[results.len() - 1]);
        let cap = usize::try_from(request.max_edges).unwrap_or(usize::MAX).min(MAX_PATH_EDGES);
        if results[last].edges.len() > cap {
            return Err("a path is over its edge cap");
        }
    }
    if results.len() != requests.len() {
        return Err("a request has no answer");
    }
    Ok(results)
}
