//! The route seam: where a bound `traffic.routes@1` provider meets the trip engine (docs/WASM-PROVIDER-CONTRACT.md
//! section 5).
//!
//! A [`SeamLink`] owns the provider session and the projection it was published from. It lives in the simulator's
//! trip worker state, outside the worker thread, so joining or restarting the worker never re-opens the provider.
//! Each pass the main thread hands the link, the city generation and the journal marks to the worker inside the batch
//! mirror ([`RoutePass`]); the worker publishes what changed before its first search, then the snapshot world asks
//! the link for every eligible leg.
//!
//! - **Shadow** runs the game's own search as before, then asks the provider the same question, validates its answer
//!   and only counts whether it agreed. Nothing it answers is ever written.
//! - **Authoritative** asks the provider instead of searching. A path is validated and re-encoded as the game's
//!   compressed route; `Unreachable` fails the leg; an explicit `Delegate` runs the game's search once. A fault (an
//!   invalid path, a refused or broken exchange) discards the source being searched and pauses the link: from then on
//!   eligible legs make no provider call and no native search until the link is replaced. There is no silent
//!   fallback to the game's search.
//!
//! The slice routes every leg to a place (`TripGoal::Place`): one-way freight legs, both legs of round trips, and
//! the return legs of multimodal round trips, which carry a preset transfer cell. A search for candidate
//! destinations, a continued search (a split trip's rest) and a resumed one (a delegated search that ran out of time)
//! are predeclared delegates: they are searched natively and counted, never sent. A round trip enters the city only
//! with both legs: a fault on either leg drops the whole source. The questions of one source's freight legs
//! share a `Solve`, up to [`MAX_REQUESTS`] at a time, in trip order; an answer is taken only for the very question its
//! leg asks (see `SnapshotWorld::answer`).
//!
//! Nothing here runs in a vanilla game: with no link installed the mirror carries no [`RoutePass`] and the trip pass
//! takes exactly its old path.

pub(crate) mod encode;
pub(crate) mod inline;
pub(crate) mod port_mods;
pub(crate) mod validate;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use avenue_mod_api::provider::schema::{MAX_REQUESTS, OpenRecord, ReadyRecord, RouteRequest, RouteResult};
use avenue_mod_api::types::SystemId;
use avenue_mod_api::{Hook, RouteCommittedEvent, RouteCostTransformEvent};

use super::projection::costs::{self, CostAnswer};
use super::projection::journal::Marks;
use super::projection::pages::{Delta, Projection};
use super::projection::port::{PortFault, RoutePort, Session, open_record};
use super::snapshot::SnapshotWorld;

/// The provider store the host offers in `Open` (the metered provider instance caps its memory there).
const STORE_BYTES: u32 = 64 << 20;

/// A provider endpoint the worker thread can own.
pub(crate) type BoxPort = Box<dyn RoutePort + Send>;

impl RoutePort for BoxPort {
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault> {
        (**self).open(open)
    }
    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault> {
        (**self).publish(delta)
    }
    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault> {
        (**self).solve(revision, requests, out)
    }
    fn cancel(&mut self, sequence: u64) {
        (**self).cancel(sequence);
    }
    fn close(&mut self) {
        (**self).close();
    }
}

/// What the provider's answers do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeamMode {
    /// Compared with the game's own search and discarded.
    Shadow,
    /// Routed by the provider; committed only after validation.
    Authoritative,
}

/// What the seam did, for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeamStats {
    /// Shadow answers compared with the game's search.
    pub asked: u64,
    pub agreed: u64,
    pub differed: u64,
    /// Answers the validator refused.
    pub invalid: u64,
    /// Explicit `Delegate` answers.
    pub delegated: u64,
    /// Game searches run with a link installed: ineligible legs and delegates.
    pub native_searches: u64,
    /// Requests sent to the provider.
    pub requests: u64,
    /// Chunks dropped because the network moved under an authoritative pass.
    pub stale: u64,
    /// Chunks of an authoritative pass applied by reconciliation (must stay zero).
    pub reconciled_applies: u64,
    /// Eligible legs refused while the link was paused.
    pub paused_legs: u64,
    /// Publications sent (baselines and deltas).
    pub publishes: u64,
}

/// The provider session of one simulator, kept across passes and worker restarts.
pub(crate) struct SeamLink {
    mode: SeamMode,
    system: u32,
    store_bytes: u32,
    /// The endpoint while no session is open.
    port: Option<BoxPort>,
    session: Option<Session<BoxPort>>,
    projection: Option<Projection>,
    /// The next pass rescans every tile (a pass carrying marks was lost before its publication).
    rescan: bool,
    next_request: u64,
    paused: Option<String>,
    stats: SeamStats,
    /// Round trips are eligible (outward and return legs, transfer legs included); always on outside tests.
    round_trips: bool,
    /// The most requests one `Solve` carries.
    batch_limit: usize,
    /// The cost adjustments the game thread gathered for the next publication; `None`: keep the pricing in force.
    staged_costs: Option<Vec<CostAnswer>>,
    /// Whether the pricing in force (or staged) moves any cost, so dropping the last pricer republishes the game's.
    priced: bool,
    /// Why cost adjustment lists were refused, oldest first, at most [`MAX_COST_REFUSALS`].
    cost_refusals: Vec<String>,
    /// The committed-route notices (`RouteCommitted`) waiting for the next observation boundary, oldest first, at
    /// most [`MAX_ROUTE_NOTICES`].
    notices: VecDeque<RouteCommittedEvent>,
    /// Notices dropped from the full queue since the last delivery.
    lost_notices: u64,
    /// Every notice delivered so far, for tests.
    #[cfg(test)]
    delivered: Vec<RouteCommittedEvent>,
}

/// The most refusal lines of cost adjustments a link keeps.
const MAX_COST_REFUSALS: usize = 64;

/// The most committed-route notices a link holds between two deliveries; past it the oldest are dropped and counted.
pub(crate) const MAX_ROUTE_NOTICES: usize = 1024;

impl std::fmt::Debug for SeamLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeamLink")
            .field("mode", &self.mode)
            .field("paused", &self.paused)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

/// The shared handle the simulator and the worker hold.
pub(crate) type SeamHandle = Arc<Mutex<SeamLink>>;

/// Locks a link; a link poisoned by a panicking worker is still read (its state is plain data).
pub(crate) fn lock(link: &SeamHandle) -> MutexGuard<'_, SeamLink> {
    link.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What one pass hands the worker: the link, the city generation and the journal marks since the last pass.
#[derive(Clone, Debug)]
pub(crate) struct RoutePass {
    pub link: SeamHandle,
    pub city: u64,
    pub marks: Marks,
}

impl RoutePass {
    /// The pass of `link` for city generation `city` carrying `marks`, built on the game thread. When the pass will
    /// publish, the running mods' cost transforms are asked here, never on the worker (`RouteCostTransform`); with no
    /// listener no event is built and nothing is asked.
    pub(crate) fn new(link: SeamHandle, city: u64, marks: Marks) -> RoutePass {
        let wanted = av_mods::site::wants(Hook::RouteCostTransform);
        stage_cost_transforms(&link, city, &marks, wanted, |event| {
            av_mods::site::route_cost_transform(|| event)
                .into_iter()
                .map(|(owner, deltas)| (owner.as_str().to_owned(), deltas))
                .collect()
        });
        RoutePass { link, city, marks }
    }
}

/// A test's stand-in for the running mods' cost transforms of a pass with no provider bound (the mods' subscription
/// table is process-wide; this is per test thread).
#[cfg(test)]
type TestPricer = std::rc::Rc<dyn Fn(&RouteCostTransformEvent) -> Vec<CostAnswer>>;

#[cfg(test)]
thread_local! {
    static TEST_PRICER: std::cell::RefCell<Option<TestPricer>> = const { std::cell::RefCell::new(None) };
}

/// Installs (`Some`) or removes a test pricer on this thread.
#[cfg(test)]
pub(crate) fn set_test_pricer(pricer: Option<TestPricer>) {
    TEST_PRICER.with(|p| *p.borrow_mut() = pricer);
}

#[cfg(test)]
fn test_pricer() -> Option<TestPricer> {
    TEST_PRICER.with(|p| p.borrow().clone())
}

/// Whether a running mod transforms route costs (`RouteCostTransform`): one relaxed load with no listener.
pub(crate) fn native_pricing_wanted() -> bool {
    #[cfg(test)]
    if test_pricer().is_some() {
        return true;
    }
    av_mods::site::wants(Hook::RouteCostTransform)
}

/// The running mods' cost adjustment lists for a pass with no provider bound, asked on the game thread when its batch
/// is gathered, in load order; `None` with no listener, and then `event` is never built.
pub(crate) fn native_cost_answers(event: impl FnOnce() -> RouteCostTransformEvent) -> Option<Vec<CostAnswer>> {
    #[cfg(test)]
    if let Some(pricer) = test_pricer() {
        return Some(pricer(&event()));
    }
    if !av_mods::site::wants(Hook::RouteCostTransform) {
        return None;
    }
    let answers = av_mods::site::route_cost_transform(event);
    Some(answers.into_iter().map(|(owner, deltas)| (owner.as_str().to_owned(), deltas)).collect())
}

/// Asks `ask` for the cost adjustments of the publication the pass of `marks` makes, once, and stages them on the
/// link; nothing when the pass publishes nothing. With no listener (`wanted` false) the pricing in force, if any, is
/// replaced by none.
pub(crate) fn stage_cost_transforms(
    link: &SeamHandle,
    city: u64,
    marks: &Marks,
    wanted: bool,
    ask: impl FnOnce(RouteCostTransformEvent) -> Vec<CostAnswer>,
) {
    let mut link = lock(link);
    if !link.publishes_next(city, marks) {
        return;
    }
    if wanted {
        let (graph, inputs) = match link.projection.as_ref().filter(|p| p.city() == city) {
            Some(projection) => (projection.revision().0, projection.revision().1.saturating_add(1)),
            None => (1, 0),
        };
        let answers = ask(RouteCostTransformEvent { city, graph, inputs });
        link.priced = !answers.is_empty();
        link.staged_costs = Some(answers);
    } else if link.priced {
        link.priced = false;
        link.staged_costs = Some(Vec::new());
    }
}

impl SeamLink {
    /// A link over `port` for the slot whose system id is `system`.
    pub(crate) fn new(mode: SeamMode, port: BoxPort, system: u32) -> SeamLink {
        SeamLink {
            mode,
            system,
            store_bytes: STORE_BYTES,
            port: Some(port),
            session: None,
            projection: None,
            rescan: false,
            next_request: 1,
            paused: None,
            stats: SeamStats::default(),
            round_trips: true,
            batch_limit: MAX_REQUESTS,
            staged_costs: None,
            priced: false,
            cost_refusals: Vec::new(),
            notices: VecDeque::new(),
            lost_notices: 0,
            #[cfg(test)]
            delivered: Vec::new(),
        }
    }

    /// The slot's system id.
    pub(crate) fn system(&self) -> u32 {
        self.system
    }

    /// Queues the notices of a committed chunk, in commit order. A full queue drops its oldest notice for each new one
    /// and counts it.
    pub(crate) fn queue_notices(&mut self, notices: Vec<RouteCommittedEvent>) {
        for notice in notices {
            if self.notices.len() == MAX_ROUTE_NOTICES {
                self.notices.pop_front();
                self.lost_notices += 1;
            }
            self.notices.push_back(notice);
        }
    }

    /// Takes the queued notices for delivery, oldest first. After a loss a resync notice comes first: `request` 0 (no
    /// request has id 0) and `sequence` the number of notices lost, for the city of the oldest kept notice.
    pub(crate) fn take_notices(&mut self) -> Vec<RouteCommittedEvent> {
        let mut out = Vec::with_capacity(self.notices.len() + usize::from(self.lost_notices > 0));
        if self.lost_notices > 0 {
            let city = self.notices.front().map_or(0, |n| n.city);
            out.push(RouteCommittedEvent {
                city,
                sequence: std::mem::take(&mut self.lost_notices),
                request: 0,
                system: SystemId(self.system),
                edges: 0,
                cost_ms: 0,
                transfers: 0,
            });
        }
        out.extend(self.notices.drain(..));
        #[cfg(test)]
        self.delivered.extend_from_slice(&out);
        out
    }

    /// Every notice delivered so far followed by those still queued (which this delivers).
    #[cfg(test)]
    pub(crate) fn notices(&mut self) -> Vec<RouteCommittedEvent> {
        self.take_notices();
        self.delivered.clone()
    }

    /// Whether the next pass for `city` with `marks` may publish: a new city, a rescan, or something marked.
    fn publishes_next(&self, city: u64, marks: &Marks) -> bool {
        let marked = match marks {
            Marks::Some(marks) => !marks.is_empty(),
            Marks::Overflowed => true,
        };
        self.paused.is_none() && (marked || self.rescan || self.projection.as_ref().is_none_or(|p| p.city() != city))
    }

    /// Why cost adjustment lists were refused, oldest first.
    #[cfg(test)]
    pub(crate) fn cost_refusals(&self) -> &[String] {
        &self.cost_refusals
    }

    /// Composes the staged cost adjustments, if any, against `world` into `projection`; a refused list is reported
    /// once.
    fn apply_staged_costs(&mut self, projection: &mut Projection, world: &SnapshotWorld) {
        let Some(answers) = self.staged_costs.take() else { return };
        let composed = costs::compose(world, &answers);
        for why in composed.refused {
            eprintln!("[traffic] {why}");
            if self.cost_refusals.len() == MAX_COST_REFUSALS {
                self.cost_refusals.remove(0);
            }
            self.cost_refusals.push(why);
        }
        projection.set_costs(composed.costs);
    }

    /// The link as a shared handle.
    pub(crate) fn into_handle(self) -> SeamHandle {
        Arc::new(Mutex::new(self))
    }

    pub(crate) fn mode(&self) -> SeamMode {
        self.mode
    }

    /// Whether round trips are eligible: the outward leg, then the return leg once the outward one was validated. On
    /// by default; a test turns it off to scope itself to one-way legs.
    #[cfg(test)]
    pub(crate) fn allow_round_trips(&mut self, on: bool) {
        self.round_trips = on;
    }

    /// Whether round trips are eligible.
    pub(crate) fn round_trips(&self) -> bool {
        self.round_trips
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> SeamStats {
        self.stats
    }

    pub(crate) fn stats_mut(&mut self) -> &mut SeamStats {
        &mut self.stats
    }

    /// Why the link is paused, if it is.
    pub(crate) fn paused(&self) -> Option<&str> {
        self.paused.as_deref()
    }

    /// The projection published last, if any.
    pub(crate) fn projection(&self) -> Option<&Projection> {
        self.projection.as_ref()
    }

    /// Pauses the link with a diagnostic; the first reason is kept.
    pub(crate) fn pause(&mut self, why: String) {
        if self.paused.is_none() {
            eprintln!("[traffic] the route provider is paused: {why}");
            self.paused = Some(why);
        }
    }

    /// The marks a pass carried were lost before the worker published them: the next pass rescans every tile.
    pub(crate) fn invalidate(&mut self) {
        self.rescan = true;
    }

    /// Publishes the pass's world before its first search: a baseline for a new city (opening the session), a delta
    /// of the marked tiles otherwise, nothing when nothing changed. A failure pauses the link.
    pub(crate) fn begin_pass(&mut self, city: u64, world: &SnapshotWorld, marks: &Marks) {
        if self.paused.is_some() {
            return;
        }
        if let Err(why) = self.publish(city, world, marks) {
            self.pause(why);
        }
    }

    fn publish(&mut self, city: u64, world: &SnapshotWorld, marks: &Marks) -> Result<(), String> {
        if self.projection.as_ref().is_none_or(|p| p.city() != city) {
            if let Some(session) = self.session.take() {
                self.port = Some(session.close());
            }
            self.projection = None;
            let refused = |f| format!("the projection is refused: {f:?}");
            let mut projection = Projection::new(city, world.mirror.cell_shift).map_err(refused)?;
            self.apply_staged_costs(&mut projection, world);
            let delta = projection.baseline(world).map_err(refused)?;
            let port = self.port.take().ok_or("the provider endpoint is gone")?;
            let open = open_record(&projection, self.system, self.store_bytes);
            let mut session =
                Session::open(port, &projection, &open).map_err(|f| format!("the provider refused Open: {f:?}"))?;
            session
                .publish(&mut projection, world, &delta)
                .map_err(|f| format!("the provider refused the baseline: {f:?}"))?;
            self.stats.publishes += 1;
            self.session = Some(session);
            self.projection = Some(projection);
            self.rescan = false;
            return Ok(());
        }
        let marks = if self.rescan { &Marks::Overflowed } else { marks };
        let mut projection = self.projection.take().expect("checked above");
        self.apply_staged_costs(&mut projection, world);
        self.projection = Some(projection);
        let projection = self.projection.as_mut().expect("put back above");
        let session = self.session.as_mut().ok_or("no provider session is open")?;
        if let Some(delta) = projection.advance(world, marks).map_err(|f| format!("the projection failed: {f:?}"))? {
            session
                .publish(projection, world, &delta)
                .map_err(|f| format!("the provider refused the update: {f:?}"))?;
            self.stats.publishes += 1;
        }
        self.rescan = false;
        Ok(())
    }

    /// The most requests one `Solve` of this link carries: [`MAX_REQUESTS`] unless a test lowers it.
    pub(crate) fn batch_limit(&self) -> usize {
        self.batch_limit
    }

    /// Sets the most requests one `Solve` carries (1: one request per solve), at most [`MAX_REQUESTS`].
    #[cfg(test)]
    pub(crate) fn set_batch_limit(&mut self, limit: usize) {
        self.batch_limit = limit.clamp(1, MAX_REQUESTS);
    }

    /// Sends `requests` as one `Solve` pinned to the acknowledged revision, numbered in order, and returns their
    /// answers, one per request in the same order, with the session's sequence number of that solve. More than
    /// [`MAX_REQUESTS`] (or none) is refused before any request is numbered or sent.
    ///
    /// # Errors
    /// A diagnostic naming the requests, the fault and the revision.
    pub(crate) fn solve_batch(&mut self, requests: &mut [RouteRequest]) -> Result<(Vec<RouteResult>, u64), String> {
        if requests.is_empty() || requests.len() > MAX_REQUESTS {
            return Err(format!("{} requests in one solve (1 to {MAX_REQUESTS})", requests.len()));
        }
        for request in requests.iter_mut() {
            request.id = self.next_request;
            self.next_request += 1;
        }
        self.stats.requests += requests.len() as u64;
        let (first, last) = (requests[0].id, requests[requests.len() - 1].id);
        let named = if first == last { format!("request {first}") } else { format!("requests {first}..={last}") };
        let revision = self.projection.as_ref().map(Projection::revision);
        let Some(session) = self.session.as_mut() else {
            return Err(format!("{named}: no provider session is open"));
        };
        let mut out = Vec::with_capacity(requests.len());
        let tag = session.solve(requests, &mut out).map_err(|f| format!("{named}: {f:?} at revision {revision:?}"))?;
        let sequence = tag.sequence;
        let results =
            session.accept(tag, out).ok_or_else(|| format!("{named}: the answer is stale at revision {revision:?}"))?;
        if let Some((asked, _)) = requests.iter().zip(&results).find(|(asked, result)| result.request != asked.id) {
            return Err(format!("request {}: no answer to it at revision {revision:?}", asked.id));
        }
        Ok((results, sequence))
    }
}
