//! Behaviour of the generated schema: tag tables, payload round trips, caps refused from the count prefix, and frame
//! checks that run on the header before any payload is decoded.

use super::schema::{
    AckRecord, BeginRecord, CancelRecord, CloseRecord, ClosedRecord, ContinueRecord, DemandAnswer,
    DemandModifiersRecord, DemandModifiersReply, ENVELOPE_VERSION, Envelope, ErrorCode, ErrorRecord, HEADER_BYTES,
    MAX_FRAME, MAX_PATH_EDGES, MAX_PAYLOAD, MAX_REQUESTS, OPS, OpenRecord, PageKind, PageRecord, PendingRecord,
    ProviderDecl, ProviderOp, ProviderReply, ReadyRecord, ReplyBody, RequestBody, ResultKind, ResultsRecord,
    RouteRequest, RouteResult, SealRecord, SolveRecord, check_header, read_frame, write_frame,
};
use crate::wire::{WireError, from_bytes, to_bytes};

fn header(op: u16) -> Envelope {
    Envelope { version: ENVELOPE_VERSION, op, count: 1, sequence: 1, ..Envelope::default() }
}

/// Behaviour: the operation tags are exactly the contract's table, requests 1..=8 in table order and replies `0x8000 |`
/// the request they answer, with `Error` at `0x80FF`; a tag of one namespace is unknown in the other.
/// Why: compiled guests carry these numbers; the two namespaces keep a reply from ever being read as a request.
#[test]
fn op_tags_are_pinned_and_the_namespaces_are_distinct() {
    let expected: &[(u16, &str)] = &[
        (1, "open"),
        (2, "begin"),
        (3, "page"),
        (4, "seal"),
        (5, "solve"),
        (6, "continue"),
        (7, "cancel"),
        (8, "close"),
        (9, "demand_modifiers"),
        (0x8001, "ready"),
        (0x8003, "ack"),
        (0x8005, "results"),
        (0x8006, "pending"),
        (0x8008, "closed"),
        (0x8009, "modifiers"),
        (0x80ff, "error"),
    ];
    assert_eq!(OPS, expected);
    for &op in ProviderOp::ALL {
        assert_eq!(ProviderOp::from_tag(op.tag()), Some(op));
        assert_eq!(ProviderReply::from_tag(op.tag()), None, "{op:?}");
        assert_eq!(op.tag() & 0x8000, 0);
    }
    for &reply in ProviderReply::ALL {
        assert_eq!(ProviderReply::from_tag(reply.tag()), Some(reply));
        assert_eq!(ProviderOp::from_tag(reply.tag()), None, "{reply:?}");
        assert_eq!(reply.tag() & 0x8000, 0x8000);
    }
    assert_eq!(ProviderOp::from_tag(0), None);
    assert_eq!(ProviderOp::from_tag(10), None);
    assert_eq!(ProviderReply::from_tag(0x8002), None, "Begin, Page and Seal share the one Ack");
}

/// Behaviour: the error codes are 1..=7 and the page and result kinds 0..=2, with these names; a number outside the
/// set reads as `None`, and as a wire field it is refused.
#[test]
fn codes_and_kinds_are_pinned() {
    let codes: Vec<(u16, &str)> = ErrorCode::ALL.iter().map(|code| (code.raw(), code.name())).collect();
    assert_eq!(
        codes,
        [
            (1, "bad_envelope"),
            (2, "unknown_op"),
            (3, "out_of_order_page"),
            (4, "missing_base"),
            (5, "digest_mismatch"),
            (6, "capacity_exceeded"),
            (7, "provider_error"),
        ]
    );
    assert_eq!(ErrorCode::from_raw(0), None);
    assert_eq!(ErrorCode::from_raw(8), None);
    let pages: Vec<u8> = PageKind::ALL.iter().map(|kind| kind.raw()).collect();
    assert_eq!(pages, [0, 1, 2]);
    let results: Vec<u8> = ResultKind::ALL.iter().map(|kind| kind.raw()).collect();
    assert_eq!(results, [0, 1, 2]);
    assert_eq!(from_bytes::<PageKind>(&[3]), Err(WireError::BadTag(3)));
    let unknown_result = [7, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0];
    assert_eq!(from_bytes::<RouteResult>(&unknown_result), Err(WireError::BadTag(3)));
}

/// A `u32` count followed by nothing: a list that claims `count` items it does not have.
fn claims(count: u32) -> Vec<u8> {
    count.to_le_bytes().to_vec()
}

/// Behaviour: a capped list or byte string over its cap is refused as `TooLarge` from its count prefix alone, before
/// any item is read (a count just at the cap with no items runs short instead), and a list at the cap round trips.
/// Why: the host validates lengths against the quota before it allocates; a guest must not make it decode 4 billion
/// claimed edges to find out.
#[test]
fn capped_fields_are_refused_from_their_count() {
    let max_requests = u32::try_from(MAX_REQUESTS).expect("fits");
    assert_eq!(from_bytes::<SolveRecord>(&claims(max_requests + 1)), Err(WireError::TooLarge));
    assert_eq!(from_bytes::<SolveRecord>(&claims(max_requests)), Err(WireError::Truncated));
    assert_eq!(from_bytes::<ResultsRecord>(&claims(u32::MAX)), Err(WireError::TooLarge));
    let mut result = 7u64.to_le_bytes().to_vec();
    result.push(0);
    let over_path = [result.as_slice(), &claims(u32::try_from(MAX_PATH_EDGES).expect("fits") + 1)].concat();
    assert_eq!(from_bytes::<RouteResult>(&over_path), Err(WireError::TooLarge));
    let over_context = [&5u16.to_le_bytes()[..], &4u16.to_le_bytes(), &claims(257)].concat();
    assert_eq!(from_bytes::<ErrorRecord>(&over_context), Err(WireError::TooLarge));
    let over_body = [&[1u8][..], &[0; 8], &claims(u32::try_from(MAX_PAYLOAD).expect("fits") + 1)].concat();
    assert_eq!(from_bytes::<PageRecord>(&over_body), Err(WireError::TooLarge));
    assert_eq!(from_bytes::<ProviderDecl>(&claims(65)), Err(WireError::TooLarge));

    let full = SolveRecord { requests: vec![RouteRequest::default(); MAX_REQUESTS] };
    assert_eq!(from_bytes::<SolveRecord>(&to_bytes(&full)), Ok(full));
    let longest = RouteResult { request: 1, kind: ResultKind::Path, edges: (0..16_384).collect() };
    assert_eq!(from_bytes::<RouteResult>(&to_bytes(&longest)), Ok(longest));
}

/// Behaviour: every request and reply payload encodes and decodes back by its operation, and decoding a payload under
/// another operation's record does not give the same value.
#[test]
fn payloads_round_trip_by_operation() {
    let requests = [
        RequestBody::Open(OpenRecord { system: 1, columns: 0xf, ..OpenRecord::default() }),
        RequestBody::Begin(BeginRecord { target_graph: 1, pages: 2, baseline: true, ..BeginRecord::default() }),
        RequestBody::Page(PageRecord { kind: PageKind::Tombstone, page: 3, epoch: 1, body: vec![] }),
        RequestBody::Seal(SealRecord { graph: 1, inputs: 1, digest: 9 }),
        RequestBody::Solve(SolveRecord { requests: vec![RouteRequest { id: 4, ..RouteRequest::default() }] }),
        RequestBody::Continue(ContinueRecord { cursor: 1, allowance: 2 }),
        RequestBody::Cancel(CancelRecord { target_sequence: 5 }),
        RequestBody::Close(CloseRecord {}),
        RequestBody::DemandModifiers(DemandModifiersRecord {
            system: 1,
            date_day: 2,
            ..DemandModifiersRecord::default()
        }),
    ];
    let ops: Vec<ProviderOp> = requests.iter().map(RequestBody::op).collect();
    assert_eq!(ops, ProviderOp::ALL);
    for body in &requests {
        let mut payload = Vec::new();
        body.encode_payload(&mut payload);
        assert_eq!(RequestBody::decode_payload(body.op(), &payload).as_ref(), Ok(body));
    }
    let replies = [
        ReplyBody::Ready(ReadyRecord { system: 1, columns: 0xf, workspace_bytes: 3 }),
        ReplyBody::Ack(AckRecord { part: 1, digest: 0 }),
        ReplyBody::Results(ResultsRecord {
            results: vec![RouteResult { request: 4, kind: ResultKind::Unreachable, edges: vec![] }],
        }),
        ReplyBody::Pending(PendingRecord { cursor: 2, done: 1 }),
        ReplyBody::Closed(ClosedRecord {}),
        ReplyBody::DemandModifiers(DemandModifiersReply { kind: DemandAnswer::Delegate, values: vec![] }),
        ReplyBody::Error(ErrorRecord { code: ErrorCode::MissingBase.raw(), op: 2, context: b"base".to_vec() }),
    ];
    let tags: Vec<ProviderReply> = replies.iter().map(ReplyBody::op).collect();
    assert_eq!(tags, ProviderReply::ALL);
    for body in &replies {
        let mut payload = Vec::new();
        body.encode_payload(&mut payload);
        assert_eq!(ReplyBody::decode_payload(body.op(), &payload).as_ref(), Ok(body));
    }
    let seal = to_bytes(&SealRecord { graph: 1, inputs: 1, digest: 9 });
    assert_eq!(RequestBody::decode_payload(ProviderOp::Cancel, &seal), Err(WireError::Trailing));
}

/// Behaviour: a frame is refused on its header before its payload is touched: short, oversize, wrong version, a set
/// flag, a zero count, a part past the count, a payload length over the cap or not matching the bytes that follow,
/// a trailing byte. A good frame splits into its header and exactly its payload.
/// Why: the contract validates lengths against the actual buffer before allocating, with checked arithmetic.
#[test]
fn frames_are_checked_on_their_header_first() {
    let mut frame = Vec::new();
    let seal = SealRecord { graph: 17, inputs: 5, digest: 1 };
    write_frame(header(ProviderOp::Seal.tag()), &seal, &mut frame).expect("a good frame");
    assert_eq!(frame.len(), HEADER_BYTES + 24);
    let (read, payload) = read_frame(&frame).expect("reads back");
    assert_eq!((read.op, read.payload_len, read.part, read.count), (4, 24, 0, 1));
    assert_eq!(from_bytes::<SealRecord>(payload), Ok(seal));

    let with = |edit: fn(&mut Envelope)| {
        let mut envelope = read.clone();
        edit(&mut envelope);
        [to_bytes(&envelope).as_slice(), payload].concat()
    };
    assert_eq!(read_frame(&frame[..HEADER_BYTES - 1]).err(), Some(ErrorCode::BadEnvelope), "short");
    assert_eq!(read_frame(&with(|e| e.version = 2)).err(), Some(ErrorCode::BadEnvelope), "version");
    assert_eq!(read_frame(&with(|e| e.flags = 1)).err(), Some(ErrorCode::BadEnvelope), "flags");
    assert_eq!(read_frame(&with(|e| e.count = 0)).err(), Some(ErrorCode::BadEnvelope), "count 0");
    assert_eq!(read_frame(&with(|e| e.part = 1)).err(), Some(ErrorCode::BadEnvelope), "part == count");
    assert_eq!(read_frame(&with(|e| e.payload_len = 23)).err(), Some(ErrorCode::BadEnvelope), "length");
    assert_eq!(read_frame(&with(|e| e.payload_len = u32::MAX)).err(), Some(ErrorCode::CapacityExceeded));
    let trailing = [frame.as_slice(), &[0]].concat();
    assert_eq!(read_frame(&trailing).err(), Some(ErrorCode::BadEnvelope), "trailing");
    assert_eq!(read_frame(&vec![0; MAX_FRAME + 1]).err(), Some(ErrorCode::CapacityExceeded), "oversize");

    let huge = Envelope { payload_len: u32::MAX, ..header(1) };
    assert_eq!(check_header(&huge), Err(ErrorCode::CapacityExceeded), "a function of the 68 bytes only");
    let two_parts = Envelope { part: 1, count: 2, payload_len: 0, ..header(3) };
    assert_eq!(check_header(&two_parts), Ok(()));
}

/// Behaviour: a payload over the cap is refused by `write_frame` and leaves the output as it was; so is a header the
/// check refuses.
#[test]
fn write_frame_refuses_an_oversize_payload() {
    let mut out = vec![9u8; 3];
    let page = PageRecord { kind: PageKind::Topology, page: 0, epoch: 0, body: vec![0; MAX_PAYLOAD] };
    assert_eq!(write_frame(header(3), &page, &mut out), Err(ErrorCode::CapacityExceeded));
    assert_eq!(out, [9, 9, 9]);
    let flagged = Envelope { flags: 1, ..header(3) };
    assert_eq!(write_frame(flagged, &CloseRecord {}, &mut out), Err(ErrorCode::BadEnvelope));
    assert_eq!(out, [9, 9, 9]);
    let fits = PageRecord { body: vec![0; MAX_PAYLOAD - 13], ..page };
    write_frame(header(3), &fits, &mut out).expect("exactly the cap");
    assert_eq!(out.len(), 3 + HEADER_BYTES + MAX_PAYLOAD);
}
