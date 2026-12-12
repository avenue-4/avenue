//! A native harness for route providers: it drives the guest's own [`Driver`] with the host's frame encoder and
//! checks every reply as the host does (header, echoed identity, part order, whole payload), so a provider crate can
//! test its routes without wasm and compare them with its compiled guest.

use super::guest::Driver;
use super::schema::{
    BeginRecord, ENVELOPE_VERSION, Envelope, ErrorRecord, OpenRecord, PageRecord, ProviderReply, ReadyRecord,
    ReplyBody, RequestBody, ResultKind, RouteRequest, RouteResult, SealRecord, read_frame, write_frame,
};
use super::sdk::TrafficRoutes;
use crate::wire::{Wire, WireError};

/// Why the harness refused a reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HarnessError {
    /// The provider answered with an error record.
    Guest(ErrorRecord),
    /// The provider answered nothing.
    Empty,
    /// The reply broke the envelope rules.
    Malformed(&'static str),
}

/// A provider driven natively, as the host would drive its instance.
pub struct Harness {
    driver: Driver,
    city: u64,
    generation: u64,
    sequence: u64,
    frame: Vec<u8>,
    reply: Vec<u8>,
}

/// A request payload as a wire value.
struct Payload<'a>(&'a RequestBody);

impl Wire for Payload<'_> {
    fn encode(&self, out: &mut Vec<u8>) {
        self.0.encode_payload(out);
    }
    fn decode(_input: &mut &[u8]) -> Result<Self, WireError> {
        Err(WireError::Truncated)
    }
}

impl Harness {
    #[must_use]
    pub fn new(routes: Box<dyn TrafficRoutes>) -> Harness {
        Harness {
            driver: Driver::new(routes),
            city: 1,
            generation: 1,
            sequence: 0,
            frame: Vec::new(),
            reply: Vec::new(),
        }
    }

    /// Sends one request and answers the raw reply bytes (one or more frames), checked whole.
    ///
    /// # Errors
    /// See [`HarnessError`].
    pub fn exchange(&mut self, body: &RequestBody, revision: (u64, u64)) -> Result<Vec<ReplyBody>, HarnessError> {
        self.sequence += 1;
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: body.op().tag(),
            flags: 0,
            city: self.city,
            generation: self.generation,
            sequence: self.sequence,
            graph: revision.0,
            inputs: revision.1,
            tick: 0,
            part: 0,
            count: 1,
            payload_len: 0,
        };
        self.frame.clear();
        write_frame(header.clone(), &Payload(body), &mut self.frame)
            .map_err(|_| HarnessError::Malformed("the request is over a frame"))?;
        if !self.driver.handle(&self.frame, &mut self.reply) || self.reply.is_empty() {
            return Err(HarnessError::Empty);
        }
        let mut bodies = Vec::new();
        let mut rest = self.reply.as_slice();
        let mut part = 0;
        loop {
            let length = rest
                .get(64..68)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or(HarnessError::Malformed("the reply is shorter than a header"))?;
            let end = 68usize.checked_add(length as usize).filter(|&end| end <= rest.len());
            let end = end.ok_or(HarnessError::Malformed("the payload length passes the end of the reply"))?;
            let (reply, payload) = read_frame(&rest[..end]).map_err(|_| HarnessError::Malformed("a bad frame"))?;
            let identity = (reply.city, reply.generation, reply.sequence, reply.graph, reply.inputs);
            if identity != (header.city, header.generation, header.sequence, header.graph, header.inputs) {
                return Err(HarnessError::Malformed("the identity is not echoed"));
            }
            if reply.part != part {
                return Err(HarnessError::Malformed("the parts are out of order"));
            }
            let op = ProviderReply::from_tag(reply.op).ok_or(HarnessError::Malformed("not a reply operation"))?;
            let body = ReplyBody::decode_payload(op, payload).map_err(|_| HarnessError::Malformed("bad payload"))?;
            if let ReplyBody::Error(error) = body {
                return Err(HarnessError::Guest(error));
            }
            bodies.push(body);
            rest = &rest[end..];
            if reply.part + 1 == reply.count {
                break;
            }
            part += 1;
        }
        if rest.is_empty() { Ok(bodies) } else { Err(HarnessError::Malformed("bytes follow the last part")) }
    }

    /// The raw bytes of the last reply.
    #[must_use]
    pub fn last_reply(&self) -> &[u8] {
        &self.reply
    }

    /// Opens the session.
    ///
    /// # Errors
    /// See [`HarnessError`].
    pub fn open(&mut self, record: &OpenRecord) -> Result<ReadyRecord, HarnessError> {
        match self.exchange(&RequestBody::Open(record.clone()), (0, 0))?.pop() {
            Some(ReplyBody::Ready(ready)) => Ok(ready),
            _ => Err(HarnessError::Malformed("the open is not answered with ready")),
        }
    }

    /// Publishes one update; answers the digest the provider sealed.
    ///
    /// # Errors
    /// See [`HarnessError`].
    pub fn publish(
        &mut self,
        begin: &BeginRecord,
        pages: &[PageRecord],
        seal: &SealRecord,
    ) -> Result<u64, HarnessError> {
        let target = (begin.target_graph, begin.target_inputs);
        self.exchange(&RequestBody::Begin(begin.clone()), target)?;
        for page in pages {
            self.exchange(&RequestBody::Page(page.clone()), target)?;
        }
        match self.exchange(&RequestBody::Seal(seal.clone()), target)?.pop() {
            Some(ReplyBody::Ack(ack)) => Ok(ack.digest),
            _ => Err(HarnessError::Malformed("the seal is not acknowledged")),
        }
    }

    /// Solves `requests` against `revision`: one result per request, consecutive path entries of one request joined.
    ///
    /// # Errors
    /// See [`HarnessError`].
    pub fn solve(&mut self, revision: (u64, u64), requests: &[RouteRequest]) -> Result<Vec<RouteResult>, HarnessError> {
        let body = RequestBody::Solve(super::schema::SolveRecord { requests: requests.to_vec() });
        let mut results: Vec<RouteResult> = Vec::new();
        for reply in self.exchange(&body, revision)? {
            let ReplyBody::Results(record) = reply else {
                return Err(HarnessError::Malformed("the solve is not answered with results"));
            };
            for entry in record.results {
                match results.last_mut() {
                    Some(last) if last.request == entry.request && last.kind == ResultKind::Path => {
                        last.edges.extend(entry.edges);
                    }
                    _ => results.push(entry),
                }
            }
        }
        let ids: Vec<u64> = results.iter().map(|result| result.request).collect();
        if ids != requests.iter().map(|request| request.id).collect::<Vec<_>>() {
            return Err(HarnessError::Malformed("not one answer per request in order"));
        }
        Ok(results)
    }
}
