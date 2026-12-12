//! The av-sim side of the provider transport: the [`RoutePort`] a consumer implements, and the [`Session`] that
//! drives it in contract order, keeps the acknowledged revision, re-seeds once after a lost update and drops answers
//! computed against another city or revision.

use avenue_mod_api::provider::schema::{
    COLUMNS_V1, ErrorCode, FUEL_PER_CALL, FUEL_PER_SOLVE, MAX_CONTINUATIONS, MAX_PATH_EDGES, MAX_PAYLOAD,
    MAX_REPLY_PAGES, MAX_REQUESTS, OpenRecord, PROJECTION_SCHEMA, ReadyRecord, RouteRequest, RouteResult,
};

use super::super::snapshot::SnapshotWorld;
use super::pages::{Delta, Projection, ProjectionFault};

/// One provider endpoint, in contract operations.
pub(crate) trait RoutePort {
    /// `Open`; the answer must be a matching `Ready`.
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault>;
    /// `Begin`, each `Page`, `Seal`, with their acknowledgements; `Ok` only when the seal was accepted.
    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault>;
    /// `Solve` pinned to `revision`: exactly one result per request, in order.
    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault>;
    /// `Cancel` the operation of `sequence`; takes effect on the host at once.
    fn cancel(&mut self, sequence: u64);
    /// `Close` the session.
    fn close(&mut self);
}

/// Why a port operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortFault {
    /// The provider refused the operation with this code.
    Refused(ErrorCode),
    /// `Ready` accepted other columns than the ones offered.
    Columns { offered: u64, accepted: u64 },
    /// More requests than one `Solve` carries.
    TooManyRequests(usize),
    /// No revision is acknowledged yet.
    NotSealed,
    /// The answer count does not match the requests.
    ResultCount { requests: usize, results: usize },
    /// The projection could not produce the re-seed.
    Projection(ProjectionFault),
}

/// What a solve's answers were computed against; an answer is applied only under the same tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AnswerTag {
    pub city: u64,
    pub revision: (u64, u64),
    /// The session's number of the solve, which a `Cancel` names.
    pub sequence: u64,
}

/// The `Open` record of projection schema 1 for a projection, with the contract's limits.
pub(crate) fn open_record(projection: &Projection, system: u32, store_bytes: u32) -> OpenRecord {
    OpenRecord {
        system,
        slot_major: 1,
        schema: PROJECTION_SCHEMA,
        cell_shift: projection.cell_shift() as u8,
        epoch: projection.epoch(),
        columns: COLUMNS_V1,
        max_requests: MAX_REQUESTS as u16,
        max_path_edges: MAX_PATH_EDGES as u32,
        page_payload: MAX_PAYLOAD as u32,
        reply_pages: MAX_REPLY_PAGES as u16,
        fuel_per_call: FUEL_PER_CALL,
        fuel_per_solve: FUEL_PER_SOLVE,
        continuations: MAX_CONTINUATIONS as u16,
        store_bytes,
    }
}

/// One open provider session of one city generation.
pub(crate) struct Session<P: RoutePort> {
    port: P,
    city: u64,
    acknowledged: Option<(u64, u64)>,
    stale_replies: u64,
    reseeds: u64,
    solves: u64,
    /// The solve whose answers have not been accepted yet.
    outstanding: Option<u64>,
}

impl<P: RoutePort> Session<P> {
    /// Opens `port` for `projection`'s city and checks the `Ready`.
    ///
    /// # Errors
    /// The port's fault, or [`PortFault::Columns`] when `Ready` did not accept exactly the offered columns.
    pub(crate) fn open(mut port: P, projection: &Projection, open: &OpenRecord) -> Result<Session<P>, PortFault> {
        let ready = port.open(open)?;
        if ready.columns != open.columns {
            port.close();
            return Err(PortFault::Columns { offered: open.columns, accepted: ready.columns });
        }
        Ok(Session {
            port,
            city: projection.city(),
            acknowledged: None,
            stale_replies: 0,
            reseeds: 0,
            solves: 0,
            outstanding: None,
        })
    }

    pub(crate) fn port(&self) -> &P {
        &self.port
    }

    pub(crate) fn port_mut(&mut self) -> &mut P {
        &mut self.port
    }

    pub(crate) fn acknowledged(&self) -> Option<(u64, u64)> {
        self.acknowledged
    }

    /// Answers dropped because they were computed against another city or revision.
    pub(crate) fn stale_replies(&self) -> u64 {
        self.stale_replies
    }

    /// Baselines sent again after a refused update.
    pub(crate) fn reseeds(&self) -> u64 {
        self.reseeds
    }

    /// Publishes `delta`, first cancelling a solve still outstanding (its revision is about to be replaced). When the
    /// provider refuses the delta, or it does not apply on the acknowledged revision, the partial cache is dropped and
    /// the projection re-seeds exactly once with a fresh baseline.
    ///
    /// # Errors
    /// The re-seed's own fault: the session then holds no acknowledged revision.
    pub(crate) fn publish(
        &mut self,
        projection: &mut Projection,
        world: &SnapshotWorld,
        delta: &Delta,
    ) -> Result<(), PortFault> {
        if let Some(sequence) = self.outstanding.take() {
            self.port.cancel(sequence);
        }
        let applies = delta.baseline || self.acknowledged == Some(delta.base);
        if applies && self.port.publish(delta).is_ok() {
            self.acknowledged = Some(delta.target);
            return Ok(());
        }
        self.acknowledged = None;
        self.reseeds += 1;
        let baseline = projection.baseline(world).map_err(PortFault::Projection)?;
        self.port.publish(&baseline)?;
        self.acknowledged = Some(baseline.target);
        Ok(())
    }

    /// Sends one `Solve` pinned to the acknowledged revision and returns the tag its answers carry.
    ///
    /// # Errors
    /// [`PortFault::NotSealed`] before the first acknowledged revision, [`PortFault::TooManyRequests`] past
    /// [`MAX_REQUESTS`], [`PortFault::ResultCount`] when the answers do not match the requests, or the port's fault.
    pub(crate) fn solve(
        &mut self,
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<AnswerTag, PortFault> {
        let revision = self.acknowledged.ok_or(PortFault::NotSealed)?;
        if requests.len() > MAX_REQUESTS {
            return Err(PortFault::TooManyRequests(requests.len()));
        }
        out.clear();
        self.solves += 1;
        self.outstanding = Some(self.solves);
        self.port.solve(revision, requests, out)?;
        if out.len() != requests.len() {
            let results = out.len();
            out.clear();
            return Err(PortFault::ResultCount { requests: requests.len(), results });
        }
        Ok(AnswerTag { city: self.city, revision, sequence: self.solves })
    }

    /// Hands answers back for applying: `Some` only when `tag` is this city and the acknowledged revision; an answer
    /// from an older revision or another city is counted and dropped.
    pub(crate) fn accept(&mut self, tag: AnswerTag, results: Vec<RouteResult>) -> Option<Vec<RouteResult>> {
        if self.outstanding == Some(tag.sequence) {
            self.outstanding = None;
        }
        if tag.city == self.city && Some(tag.revision) == self.acknowledged {
            return Some(results);
        }
        self.stale_replies += 1;
        None
    }

    /// Closes the session.
    pub(crate) fn close(mut self) -> P {
        self.port.close();
        self.port
    }
}
