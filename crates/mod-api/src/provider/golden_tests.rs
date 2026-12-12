//! Hand-written bytes of every provider record. Nothing here uses the schema macro: each literal was worked out by
//! hand from the field order of the contract (little-endian, no padding, a `u32` count before a list), so a change of
//! the macro or of a record's field list shows up as a difference against an independent source.

use std::fmt::Debug;
use std::fmt::Write as _;

use super::schema::{
    AckRecord, BeginRecord, CancelRecord, CloseRecord, ClosedRecord, ContinueRecord, ENVELOPE_VERSION, Envelope,
    ErrorRecord, HEADER_BYTES, OpenRecord, PageKind, PageRecord, PendingRecord, ProviderDecl, ReadyRecord, ResultKind,
    ResultsRecord, RouteRect, RouteRequest, RouteResult, SealRecord, SolveRecord,
};
use crate::wire::{Wire, WireError, from_bytes, to_bytes};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex")).collect()
}

/// Encodes `value`, compares with the pinned hex, decodes the hex back to `value`, and refuses one trailing byte.
fn pin<T: Wire + PartialEq + Debug>(drift: &mut Vec<String>, name: &str, value: &T, pinned: &str) {
    let encoded = hex(&to_bytes(value));
    if encoded != pinned {
        drift.push(format!("{name}: encodes to \"{encoded}\", pinned \"{pinned}\""));
    }
    let bytes = unhex(pinned);
    match from_bytes::<T>(&bytes) {
        Ok(decoded) if decoded == *value => {}
        other => drift.push(format!("{name}: the pinned bytes decode to {other:?}")),
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    if from_bytes::<T>(&trailing) != Err(WireError::Trailing) {
        drift.push(format!("{name}: a trailing byte is not refused"));
    }
}

const ENVELOPE_HEX: &str = concat!(
    "0100",             // version 1
    "0500",             // op 5 (Solve)
    "00000000",         // flags
    "1817161514131211", // city
    "2827262524232221", // generation
    "0300000000000000", // sequence 3
    "1100000000000000", // graph 17
    "0400000000000000", // inputs 4
    "0201000000000000", // tick 0x0102
    "00000000",         // part 0
    "01000000",         // count 1
    "2a000000",         // payload_len 42
);

fn envelope() -> Envelope {
    Envelope {
        version: 1,
        op: 5,
        flags: 0,
        city: 0x1112_1314_1516_1718,
        generation: 0x2122_2324_2526_2728,
        sequence: 3,
        graph: 17,
        inputs: 4,
        tick: 0x0102,
        part: 0,
        count: 1,
        payload_len: 42,
    }
}

/// Behaviour: one hand-built value of every provider record encodes to exactly the pinned bytes, the bytes decode
/// back to the value, and a trailing byte is refused. Why: guests and hosts built at different times must agree on
/// every byte; the bytes are frozen once the slot major ships, and a guest's decoder refuses what it does not know.
#[test]
fn every_provider_record_has_pinned_bytes() {
    let mut drift = Vec::new();
    pin(&mut drift, "Envelope", &envelope(), ENVELOPE_HEX);
    let open = OpenRecord {
        system: 0x0a0b_0c0d,
        slot_major: 1,
        schema: 1,
        cell_shift: 8,
        epoch: 2,
        columns: 0xf,
        max_requests: 32,
        max_path_edges: 16_384,
        page_payload: 61_440,
        reply_pages: 16,
        fuel_per_call: 20_000_000,
        fuel_per_solve: 80_000_000,
        continuations: 16,
        store_bytes: 64 << 20,
    };
    pin(
        &mut drift,
        "OpenRecord",
        &open,
        concat!(
            "0d0c0b0a",
            "0100",
            "0100",
            "08",
            "02000000",
            "0f00000000000000",
            "2000",
            "00400000",
            "00f00000",
            "1000",
            "002d310100000000",
            "00b4c40400000000",
            "1000",
            "00000004",
        ),
    );
    let begin =
        BeginRecord { base_graph: 16, base_inputs: 4, target_graph: 17, target_inputs: 5, pages: 3, baseline: false };
    pin(
        &mut drift,
        "BeginRecord",
        &begin,
        concat!(
            "1000000000000000", // base_graph 16
            "0400000000000000", // base_inputs 4
            "1100000000000000", // target_graph 17
            "0500000000000000", // target_inputs 5
            "03000000",         // pages 3
            "00",               // baseline false
        ),
    );
    let page = PageRecord { kind: PageKind::Dynamic, page: 0x0102, epoch: 2, body: vec![0xaa, 0xbb] };
    pin(&mut drift, "PageRecord", &page, "01020100000200000002000000aabb");
    let seal = SealRecord { graph: 17, inputs: 5, digest: 0xcbf2_9ce4_8422_2325 };
    pin(&mut drift, "SealRecord", &seal, "1100000000000000050000000000000025232284e49cf2cb");
    let request = RouteRequest {
        id: 7,
        leg: 1,
        start: RouteRect { x1: -1, z1: 2, x2: 3, z2: 4 },
        goal: RouteRect { x1: 5, z1: 6, x2: 7, z2: -8 },
        start_types: 0x0001,
        allowed_types: 0x01ff,
        max_edges: 16_384,
        travellers: 3,
        purpose: 2,
    };
    let request_hex = concat!(
        "0700000000000000", // id 7
        "01",               // leg 1
        "ffff02000300",     // start x1 -1, z1 2, x2 3
        "0400",             // start z2 4
        "050006000700",     // goal x1 5, z1 6, x2 7
        "f8ff",             // goal z2 -8
        "0100",             // start_types
        "ff01",             // allowed_types
        "00400000",         // max_edges 16384
        "03000000",         // travellers 3
        "02",               // purpose 2
    );
    pin(&mut drift, "RouteRequest", &request, request_hex);
    pin(&mut drift, "SolveRecord", &SolveRecord { requests: vec![request] }, &format!("01000000{request_hex}"));
    pin(&mut drift, "RouteRect", &RouteRect { x1: -2, z1: 0x0102, x2: 0, z2: 1 }, "feff020100000100");
    pin(
        &mut drift,
        "ContinueRecord",
        &ContinueRecord { cursor: 9, allowance: 0x0102_0304_0506_0708 },
        "090000000807060504030201",
    );
    pin(&mut drift, "CancelRecord", &CancelRecord { target_sequence: 3 }, "0300000000000000");
    pin(&mut drift, "CloseRecord", &CloseRecord {}, "");
    pin(&mut drift, "ClosedRecord", &ClosedRecord {}, "");
    let ready = ReadyRecord { system: 0x0a0b_0c0d, columns: 0xf, workspace_bytes: 4 << 20 };
    pin(&mut drift, "ReadyRecord", &ready, "0d0c0b0a0f0000000000000000004000");
    pin(&mut drift, "AckRecord", &AckRecord { part: 2, digest: 0 }, "020000000000000000000000");
    let results = ResultsRecord {
        results: vec![
            RouteResult { request: 7, kind: ResultKind::Path, edges: vec![0x0102_0304, 41] },
            RouteResult { request: 8, kind: ResultKind::Delegate, edges: vec![] },
        ],
    };
    pin(
        &mut drift,
        "ResultsRecord",
        &results,
        concat!(
            "02000000",         // two results
            "0700000000000000", // request 7
            "00",               // Path
            "02000000",         // two edges
            "04030201",
            "29000000",
            "0800000000000000", // request 8
            "02",               // Delegate
            "00000000",         // no edges
        ),
    );
    pin(&mut drift, "PendingRecord", &PendingRecord { cursor: 10, done: 5 }, "0a0000000500");
    let error = ErrorRecord { code: 5, op: 4, context: b"seal".to_vec() };
    pin(&mut drift, "ErrorRecord", &error, concat!("0500", "0400", "04000000", "7365616c"));
    let decl = ProviderDecl {
        slot: "traffic.routes".to_owned(),
        major: 1,
        contract: 1,
        workspace_bytes: 4 << 20,
        columns: 0xf,
    };
    pin(
        &mut drift,
        "ProviderDecl",
        &decl,
        concat!("0e000000", "74726166666963", "2e726f75746573", "0100", "0100", "00004000", "0f00000000000000"),
    );
    assert!(drift.is_empty(), "provider record layouts changed:\n{}", drift.join("\n"));
}

/// Behaviour: the envelope is exactly 68 bytes in every case and its version constant is 1.
/// Why: the host reads the header before it trusts any length, so its size is fixed by the contract.
#[test]
fn the_envelope_is_68_bytes() {
    assert_eq!(HEADER_BYTES, 68);
    assert_eq!(ENVELOPE_VERSION, 1);
    assert_eq!(to_bytes(&envelope()).len(), HEADER_BYTES);
    assert_eq!(unhex(ENVELOPE_HEX).len(), HEADER_BYTES);
    let max = Envelope {
        version: u16::MAX,
        op: u16::MAX,
        flags: u32::MAX,
        city: u64::MAX,
        generation: u64::MAX,
        sequence: u64::MAX,
        graph: u64::MAX,
        inputs: u64::MAX,
        tick: u64::MAX,
        part: u32::MAX,
        count: u32::MAX,
        payload_len: u32::MAX,
    };
    assert_eq!(to_bytes(&max), vec![0xff; HEADER_BYTES]);
}

/// Behaviour: the records of `economy.demand@1` (one block each way, a delegation, and the economy provider
/// declaration) encode to exactly these hand-written bytes and decode back; the request and reply tags are 9 and
/// `0x8009`.
/// Why: the light slot call carries these records between guests and hosts built at different times; milli fixed
/// point keeps NaN off the wire, so every byte, the signs included, is frozen with the slot major.
#[test]
fn demand_modifiers_golden_bytes() {
    use super::schema::{
        DemandAnswer, DemandBlockAnswer, DemandBlockFacts, DemandModifiersRecord, DemandModifiersReply, ProviderOp,
        ProviderReply,
    };
    let mut drift = Vec::new();
    let block = DemandBlockFacts {
        demand: 0x0002_1010,
        demand_type: 0x1010,
        tax_min_milli: -1_500,
        tax_max_milli: 50_000,
        tax_avg_milli: 12_345,
        ordinance_factor_milli: 500,
        nation_economy_milli: 8_000,
        stored_economy_milli: -250,
        supply: 1_200,
        demand_value: -3,
    };
    let block_hex = concat!(
        "10100200", // demand 0x2_1010
        "10100000", // demand_type 0x1010
        "24faffff", // tax_min_milli -1500
        "50c30000", // tax_max_milli 50000
        "39300000", // tax_avg_milli 12345
        "f4010000", // ordinance_factor_milli 500
        "401f0000", // nation_economy_milli 8000
        "06ffffff", // stored_economy_milli -250
        "b0040000", // supply 1200
        "fdffffff", // demand_value -3
    );
    pin(&mut drift, "DemandBlockFacts", &block, block_hex);
    let facts = DemandModifiersRecord {
        system: 0x0a0b_0c0d,
        date_day: 0x0001_0203,
        neutral_floor_milli: 5_000,
        blocks: vec![block],
    };
    let facts_hex = format!(
        "{}{}",
        concat!(
            "0d0c0b0a", // system
            "03020100", // date_day
            "88130000", // neutral_floor_milli 5000
            "01000000", // one block
        ),
        block_hex
    );
    pin(&mut drift, "DemandModifiersRecord", &facts, &facts_hex);
    let answer = DemandBlockAnswer { demand: 0x0002_1010, tax_modifier_milli: -500, economy_modifier_milli: 8_250 };
    let answer_hex = concat!("10100200", "0cfeffff", "3a200000");
    pin(&mut drift, "DemandBlockAnswer", &answer, answer_hex);
    let values = DemandModifiersReply { kind: DemandAnswer::Values, values: vec![answer] };
    pin(&mut drift, "DemandModifiersReply", &values, &format!("0001000000{answer_hex}"));
    let delegate = DemandModifiersReply { kind: DemandAnswer::Delegate, values: vec![] };
    pin(&mut drift, "DemandModifiersReply (delegate)", &delegate, "0100000000");
    let decl =
        ProviderDecl { slot: "economy.demand".to_owned(), major: 1, contract: 1, workspace_bytes: 0, columns: 0 };
    pin(
        &mut drift,
        "ProviderDecl (economy)",
        &decl,
        concat!("0e000000", "65636f6e6f6d79", "2e64656d616e64", "0100", "0100", "00000000", "0000000000000000"),
    );
    assert!(drift.is_empty(), "demand record layouts changed:\n{}", drift.join("\n"));
    assert_eq!(ProviderOp::DemandModifiers.tag(), 9);
    assert_eq!(ProviderReply::DemandModifiers.tag(), 0x8009);
    assert_eq!(from_bytes::<DemandAnswer>(&[2]), Err(WireError::BadTag(2)), "an unknown answer kind is refused");
}
