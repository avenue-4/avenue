//! The first consumer: a read-only overlay that keeps the published graph in the shared `GraphCache` and never
//! routes. Every request goes through a real frame (`write_frame`, then `read_frame` and the schema decoder) before
//! it is applied, so the tests see exactly what crossed the boundary.

use avenue_mod_api::provider::graph::GraphCache;
use avenue_mod_api::provider::schema::{
    BeginRecord, CancelRecord, CloseRecord, ENVELOPE_VERSION, Envelope, MAX_FRAME, OpenRecord, ProviderOp, ReadyRecord,
    RequestBody, ResultKind, RouteRequest, RouteResult, SealRecord, SolveRecord, read_frame, write_frame,
};

use super::pages::Delta;
use super::port::{PortFault, RoutePort};

/// A port that applies deltas to a `GraphCache` and answers every request `Unreachable`.
#[derive(Default)]
pub(crate) struct OverlayPort {
    pub cache: GraphCache,
    /// Every request sent, decoded back from its frame, in order.
    pub ops: Vec<RequestBody>,
    /// The size of each frame, in the order of `ops`.
    pub frames: Vec<usize>,
    /// Loses page `k` of the next publish in transit (it is sent but never applied).
    pub drop_page: Option<usize>,
    sequence: u64,
}

impl OverlayPort {
    /// Encodes `body` in a frame, checks it, and decodes it back as the provider would.
    fn send(&mut self, body: RequestBody, revision: (u64, u64)) -> RequestBody {
        self.sequence += 1;
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: body.op().tag(),
            sequence: self.sequence,
            graph: revision.0,
            inputs: revision.1,
            part: 0,
            count: 1,
            ..Envelope::default()
        };
        let mut frame = Vec::new();
        let written = match &body {
            RequestBody::Open(r) => write_frame(header, r, &mut frame),
            RequestBody::Begin(r) => write_frame(header, r, &mut frame),
            RequestBody::Page(r) => write_frame(header, r, &mut frame),
            RequestBody::Seal(r) => write_frame(header, r, &mut frame),
            RequestBody::Solve(r) => write_frame(header, r, &mut frame),
            RequestBody::Continue(r) => write_frame(header, r, &mut frame),
            RequestBody::Cancel(r) => write_frame(header, r, &mut frame),
            RequestBody::Close(r) => write_frame(header, r, &mut frame),
            RequestBody::DemandModifiers(r) => write_frame(header, r, &mut frame),
        };
        written.expect("every request fits one frame");
        assert!(frame.len() <= MAX_FRAME);
        let (header, payload) = read_frame(&frame).expect("a frame the host wrote reads back");
        let op = ProviderOp::from_tag(header.op).expect("a request tag");
        let decoded = RequestBody::decode_payload(op, payload).expect("the payload decodes as its record");
        self.frames.push(frame.len());
        self.ops.push(decoded.clone());
        decoded
    }

    /// The operations sent since `from`, by kind.
    pub(crate) fn ops_since(&self, from: usize) -> Vec<ProviderOp> {
        self.ops[from..].iter().map(RequestBody::op).collect()
    }
}

impl RoutePort for OverlayPort {
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault> {
        let RequestBody::Open(open) = self.send(RequestBody::Open(open.clone()), (0, 0)) else { unreachable!() };
        self.cache.open(&open);
        Ok(ReadyRecord { system: open.system, columns: open.columns, workspace_bytes: 0 })
    }

    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault> {
        let begin = BeginRecord {
            base_graph: delta.base.0,
            base_inputs: delta.base.1,
            target_graph: delta.target.0,
            target_inputs: delta.target.1,
            pages: u32::try_from(delta.pages.len()).expect("pages fit a u32"),
            baseline: delta.baseline,
        };
        let RequestBody::Begin(begin) = self.send(RequestBody::Begin(begin), delta.target) else { unreachable!() };
        self.cache.begin(&begin).map_err(PortFault::Refused)?;
        let lost = self.drop_page.take();
        for (k, page) in delta.pages.iter().enumerate() {
            let RequestBody::Page(page) = self.send(RequestBody::Page(page.clone()), delta.target) else {
                unreachable!()
            };
            if lost != Some(k) {
                self.cache.page(&page).map_err(PortFault::Refused)?;
            }
        }
        let seal = SealRecord { graph: delta.target.0, inputs: delta.target.1, digest: delta.digest };
        let RequestBody::Seal(seal) = self.send(RequestBody::Seal(seal), delta.target) else { unreachable!() };
        self.cache.seal(&seal).map_err(PortFault::Refused)?;
        Ok(())
    }

    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault> {
        let RequestBody::Solve(solve) =
            self.send(RequestBody::Solve(SolveRecord { requests: requests.to_vec() }), revision)
        else {
            unreachable!()
        };
        out.extend(solve.requests.iter().map(|r| RouteResult {
            request: r.id,
            kind: ResultKind::Unreachable,
            edges: Vec::new(),
        }));
        Ok(())
    }

    fn cancel(&mut self, sequence: u64) {
        self.send(RequestBody::Cancel(CancelRecord { target_sequence: sequence }), (0, 0));
    }

    fn close(&mut self) {
        self.send(RequestBody::Close(CloseRecord {}), (0, 0));
    }
}
