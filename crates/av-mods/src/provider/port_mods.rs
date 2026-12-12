//! The route port over a booted provider mod, the factory cache behind it, and the hand-off to the simulator.
//!
//! - [`ModsRoutePort`] is one provider endpoint in contract operations (open, publish, solve, cancel, close) over a
//!   [`ProviderSession`]. It is `Send`: the simulator's route seam owns it on whichever thread runs the trip pass. A
//!   closed port opens again with a fresh instance (a new city generation), from the same factory.
//! - [`ProviderCache`] lives on the game thread. It compiles the factory of the mod holding a slot once per owner
//!   load and hands every port of that load the same factory, across passes and city reopens. When the owner is
//!   reloaded, disabled, unloaded or switched off, [`ProviderCache::sync`] retires its [`ProviderGate`]: every port
//!   of that load then refuses each operation with [`ProviderFault::StaleOwner`], which pauses the seam. The cache
//!   never answers "no provider" for a slot whose owner went away in this session: the work pauses, the game's own
//!   search does not silently resume (integrator decision for 3A/5A).
//! - [`offer_route_port`] and [`take_route_port`] are the game-thread hand-off: the app offers the port when a city
//!   opens, the simulator takes it when it binds its route seam.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use avenue_mod_api::provider::schema::{
    BeginRecord, OpenRecord, PageRecord, ReadyRecord, RouteRequest, RouteResult, SealRecord,
};

use super::engine::ProviderEngine;
use super::session::{
    ProviderDiagnostics, ProviderFactory, ProviderFault, ProviderLimits, ProviderSession, ProviderStats,
};
use crate::id::ModId;
use crate::runtime::{Mods, Timing};

/// The switch the game thread flips when the owner of a provider goes away; shared by every port of that owner's
/// load. Once retired it stays retired.
#[derive(Clone, Debug, Default)]
pub struct ProviderGate(Arc<AtomicBool>);

impl ProviderGate {
    /// Retires the gate: every port behind it refuses its next operation.
    pub fn retire(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether the owner went away.
    #[must_use]
    pub fn is_retired(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Who holds a replaceable slot: the owner, its load (slot, generation), the game system's id, and whether its hooks
/// still run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderOwner {
    pub owner: ModId,
    pub load: (u32, u32),
    pub system: u32,
    pub running: bool,
}

/// One provider endpoint over a booted provider mod, in contract operations.
pub struct ModsRoutePort {
    /// `None` for a port that was paused before any factory was made (its owner was already switched off).
    factory: Option<Arc<ProviderFactory>>,
    gate: ProviderGate,
    system: u32,
    session: Option<ProviderSession>,
}

impl std::fmt::Debug for ModsRoutePort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModsRoutePort")
            .field("system", &self.system)
            .field("paused", &self.is_paused())
            .field("open", &self.session.is_some())
            .finish_non_exhaustive()
    }
}

impl ModsRoutePort {
    fn new(factory: Option<Arc<ProviderFactory>>, gate: ProviderGate, system: u32) -> ModsRoutePort {
        ModsRoutePort { factory, gate, system, session: None }
    }

    /// A port for the game system `system` that refuses every operation with [`ProviderFault::StaleOwner`]: what
    /// the seam gets when the slot is claimed but its provider cannot run (its factory was refused, or its owner is
    /// off), so the claimed work pauses instead of falling back to the game's own search.
    #[must_use]
    pub fn paused(system: u32) -> ModsRoutePort {
        let gate = ProviderGate::default();
        gate.retire();
        ModsRoutePort::new(None, gate, system)
    }

    /// The id of the game system the port's provider replaces (the `Open` record's `system`).
    #[must_use]
    pub fn system(&self) -> u32 {
        self.system
    }

    /// Whether the owner went away: every operation is refused with [`ProviderFault::StaleOwner`].
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.factory.is_none() || self.gate.is_retired()
    }

    /// What the open session counted; `None` while no instance is open.
    #[must_use]
    pub fn session_stats(&self) -> Option<ProviderStats> {
        self.session.as_ref().map(|session| session.stats().clone())
    }

    /// The open session's diagnostics (state, revision, last refusal, guest log).
    #[must_use]
    pub fn diagnostics(&self) -> Option<ProviderDiagnostics> {
        self.session.as_ref().map(ProviderSession::diagnostics)
    }

    /// The factory, unless the owner went away; a retired port drops its instance without asking the guest.
    fn live(&mut self) -> Result<&Arc<ProviderFactory>, ProviderFault> {
        match &self.factory {
            Some(factory) if !self.gate.is_retired() => Ok(factory),
            _ => {
                self.session = None;
                Err(ProviderFault::StaleOwner)
            }
        }
    }

    fn session(&mut self, op: &'static str) -> Result<&mut ProviderSession, ProviderFault> {
        self.live()?;
        self.session.as_mut().ok_or(ProviderFault::WrongState { op, why: "the port is not open" })
    }

    /// `Open` for city generation `record.epoch`: a closed port starts a fresh instance from the cached factory, a
    /// faulted one is rebuilt, an open one is opened again (its previous generation's late replies become stale).
    ///
    /// # Errors
    /// [`ProviderFault::StaleOwner`] once the owner went away; otherwise what starting or opening refuses.
    pub fn open(&mut self, record: &OpenRecord) -> Result<ReadyRecord, ProviderFault> {
        let factory = Arc::clone(self.live()?);
        match &mut self.session {
            Some(session) if session.is_faulted() => session.rebuild()?,
            Some(_) => {}
            None => self.session = Some(factory.open(u64::from(record.epoch))?),
        }
        let session = self.session.as_mut().ok_or(ProviderFault::WrongState { op: "open", why: "no instance" })?;
        session.open(record)
    }

    /// `Begin`, every page in order, `Seal`: the revision is active only once the seal is acknowledged.
    ///
    /// # Errors
    /// [`ProviderFault::StaleOwner`] once the owner went away; otherwise as [`ProviderSession::publish`].
    pub fn publish(
        &mut self,
        begin: &BeginRecord,
        pages: &[PageRecord],
        seal: &SealRecord,
    ) -> Result<(), ProviderFault> {
        let session = self.session("publish")?;
        session.publish(begin, &mut pages.iter().cloned(), seal)
    }

    /// `Solve` pinned to `revision`, with every `Continue` it needs: exactly one result per request, in order.
    ///
    /// # Errors
    /// [`ProviderFault::StaleOwner`] once the owner went away; otherwise as [`ProviderSession::solve_all`].
    pub fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), ProviderFault> {
        let session = self.session("solve")?;
        session.solve_all(revision, requests, out)
    }

    /// Drops the solve still pending in the session, if any, at once.
    pub fn cancel(&mut self) {
        if let Some(session) = &mut self.session
            && let Some((sequence, _cursor)) = session.pending()
        {
            session.cancel(sequence);
        }
    }

    /// `Close`: the instance is dropped; the port may be opened again. Answers what the closed session counted.
    pub fn close(&mut self) -> Option<ProviderStats> {
        let session = self.session.take()?;
        Some(session.close())
    }
}

/// One cached factory: the slot it serves, the owner load it was compiled from, and its gate.
struct Entry {
    slot: String,
    major: u16,
    owner: ProviderOwner,
    factory: Option<Arc<ProviderFactory>>,
    gate: ProviderGate,
}

impl Entry {
    fn port(&self) -> ModsRoutePort {
        ModsRoutePort::new(self.factory.clone(), self.gate.clone(), self.owner.system)
    }

    fn serves(&self, slot: &str, major: u16) -> bool {
        self.slot == slot && self.major == major
    }
}

/// The provider factories of the game thread, one per slot and owner load.
pub struct ProviderCache {
    timing: Timing,
    limits: ProviderLimits,
    engine: Option<Arc<ProviderEngine>>,
    entries: Vec<Entry>,
    made: u32,
}

impl ProviderCache {
    /// An empty cache whose factories use the provider engine of `timing` and `limits`.
    #[must_use]
    pub fn new(timing: Timing, limits: ProviderLimits) -> ProviderCache {
        ProviderCache { timing, limits, engine: None, entries: Vec::new(), made: 0 }
    }

    /// Factories compiled so far.
    #[must_use]
    pub fn factories_made(&self) -> u32 {
        self.made
    }

    /// A port for `slot@major`: `None` when no mod holds it and none held it before in this session.
    ///
    /// - The running holder's cached factory is reused; a holder without one (first ask, or a new load after a
    ///   reload) has it compiled once, and the factory of its previous load is retired.
    /// - A holder that is switched off, a holder whose factory was refused (asked again), or a slot whose holder was
    ///   unloaded, gives a paused port.
    ///
    /// # Errors
    /// Inside the `Some`: what making the factory refuses (not a wasm module, `NotDeclared`, ABI v2, admission).
    pub fn route_port(&mut self, mods: &Mods, slot: &str, major: u16) -> Option<Result<ModsRoutePort, ProviderFault>> {
        let Some(owner) = mods.route_provider_owner(slot, major) else {
            let retired = self.entries.iter().find(|entry| entry.serves(slot, major) && entry.gate.is_retired())?;
            return Some(Ok(retired.port()));
        };
        if let Some(entry) = self.entries.iter().find(|entry| entry.serves(slot, major) && entry.owner == owner) {
            if !owner.running {
                entry.gate.retire();
            }
            return Some(Ok(entry.port()));
        }
        self.retire_slot(slot, major);
        if !owner.running {
            let entry = Entry { slot: slot.to_owned(), major, owner, factory: None, gate: ProviderGate::default() };
            entry.gate.retire();
            let port = entry.port();
            self.entries.push(entry);
            return Some(Ok(port));
        }
        let engine = match self.engine() {
            Ok(engine) => engine,
            Err(fault) => return Some(Err(fault)),
        };
        let factory = match mods.route_provider(&engine, slot, major, self.limits)? {
            Ok(factory) => Arc::new(factory),
            Err(fault) => {
                // Remembered as paused: the slot stays claimed by a provider that cannot run, also once its owner
                // goes away, and the refused module is not compiled again for the same load.
                let entry = Entry { slot: slot.to_owned(), major, owner, factory: None, gate: ProviderGate::default() };
                entry.gate.retire();
                self.entries.push(entry);
                return Some(Err(fault));
            }
        };
        self.made += 1;
        let entry =
            Entry { slot: slot.to_owned(), major, owner, factory: Some(factory), gate: ProviderGate::default() };
        let port = entry.port();
        self.entries.push(entry);
        Some(Ok(port))
    }

    /// Retires the gate of every cached factory whose owner load is no longer the one `mods` holds, or whose owner
    /// no longer runs. Answers how many were retired now. Cheap when nothing is cached.
    pub fn sync(&mut self, mods: &Mods) -> usize {
        let mut retired = 0;
        for entry in self.entries.iter().filter(|entry| !entry.gate.is_retired()) {
            let current = mods.route_provider_owner(&entry.slot, entry.major).as_ref() == Some(&entry.owner)
                && mods.is_running(entry.owner.owner.as_str());
            if !current {
                entry.gate.retire();
                retired += 1;
            }
        }
        retired
    }

    /// Retires and forgets every factory of `slot@major` (its holder changed).
    fn retire_slot(&mut self, slot: &str, major: u16) {
        for entry in self.entries.iter().filter(|entry| entry.serves(slot, major)) {
            entry.gate.retire();
        }
        self.entries.retain(|entry| !entry.serves(slot, major));
    }

    fn engine(&mut self) -> Result<Arc<ProviderEngine>, ProviderFault> {
        if let Some(engine) = &self.engine {
            return Ok(Arc::clone(engine));
        }
        let engine = ProviderEngine::new(self.timing)?;
        self.engine = Some(Arc::clone(&engine));
        Ok(engine)
    }
}

thread_local! {
    /// The route port the app offered at city open, until the simulator takes it.
    static OFFER: RefCell<Option<ModsRoutePort>> = const { RefCell::new(None) };
}

/// Offers the simulator of the opening city the route port of the claimed slot; `None` withdraws an offer nobody
/// took. Game thread.
pub fn offer_route_port(port: Option<ModsRoutePort>) {
    OFFER.with(|offer| *offer.borrow_mut() = port);
}

/// Takes the offered route port, if any. Game thread.
#[must_use]
pub fn take_route_port() -> Option<ModsRoutePort> {
    OFFER.with(|offer| offer.borrow_mut().take())
}
