//! The route port of a booted provider mod ([`ModsRoutePort`], av-mods) as the seam's [`RoutePort`].
//!
//! The app offers the port of the claimed `traffic.routes@1` slot at city open
//! ([`av_mods::provider::offer_route_port`]); the trip pass takes it on the game thread and binds it
//! ([`TrafficSimulator::take_offered_route_port`](super::super::TrafficSimulator)). A port whose owner is off refuses
//! every operation, so the claimed work pauses instead of falling back to the game's own search.

use av_mods::provider::{ModsRoutePort, ProviderFault};
use avenue_mod_api::provider::schema::{
    BeginRecord, ErrorCode, OpenRecord, ReadyRecord, RouteRequest, RouteResult, SealRecord,
};

use super::super::projection::pages::Delta;
use super::super::projection::port::{PortFault, RoutePort};

/// The seam's class of a provider fault. The fault's full text is reported here, once, because the seam keeps only the
/// class (its pause diagnostic adds the request and the revision).
fn fault(f: ProviderFault) -> PortFault {
    eprintln!("[traffic] the route provider failed: {f}");
    PortFault::Refused(match f {
        ProviderFault::GuestError { code, .. } => ErrorCode::from_raw(code).unwrap_or(ErrorCode::ProviderError),
        ProviderFault::DigestMismatch { .. } => ErrorCode::DigestMismatch,
        ProviderFault::Malformed { .. } | ProviderFault::EmptyReply { .. } => ErrorCode::BadEnvelope,
        _ => ErrorCode::ProviderError,
    })
}

impl RoutePort for ModsRoutePort {
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault> {
        ModsRoutePort::open(self, open).map_err(fault)
    }

    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault> {
        let begin = BeginRecord {
            base_graph: delta.base.0,
            base_inputs: delta.base.1,
            target_graph: delta.target.0,
            target_inputs: delta.target.1,
            pages: u32::try_from(delta.pages.len()).map_err(|_| PortFault::Refused(ErrorCode::CapacityExceeded))?,
            baseline: delta.baseline,
        };
        let seal = SealRecord { graph: delta.target.0, inputs: delta.target.1, digest: delta.digest };
        ModsRoutePort::publish(self, &begin, &delta.pages, &seal).map_err(fault)
    }

    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault> {
        ModsRoutePort::solve(self, revision, requests, out).map_err(fault)
    }

    fn cancel(&mut self, _sequence: u64) {
        // The av-mods session numbers its own solves; only the one still pending can be cancelled.
        ModsRoutePort::cancel(self);
    }

    fn close(&mut self) {
        let _ = ModsRoutePort::close(self);
    }
}
