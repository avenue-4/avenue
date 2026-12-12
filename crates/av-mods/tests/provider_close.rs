//! The end of a provider's work as the guest sees it (contract section 6, `Cancel` and `Close`): the host's own
//! invalidation takes effect at once, and the guest is still told, so it can drop the staged work of a solve or its
//! whole session. A small WAT guest remembers the `target_sequence` of the last `Cancel` it received and counts its
//! calls; its `Ready` reports one of them (`;;READY`) in `workspace_bytes`, so a later `Open` reads it back.

use av_mods::ModId;
use av_mods::Timing;
use av_mods::provider::{ProviderEngine, ProviderFactory, ProviderLimits, ProviderSession, Solve};
use avenue_mod_api::provider::schema::{
    BeginRecord, OpenRecord, PageKind, PageRecord, RouteRect, RouteRequest, SealRecord,
};

const SYSTEM: u32 = 0x5157_0001;

/// Answers `Ready` (`workspace_bytes` from `;;READY`), an `Ack` per publish step (the seal's digest echoed), `Pending`
/// to every `Solve`, nothing to `Cancel` (after keeping its target) and `Closed` to `Close`.
const GUEST: &str = r#"(module
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (memory (export "memory") 4)
  ;; ProviderDecl { slot: "traffic.routes", major: 1, contract: 1, workspace_bytes: 4 MiB, columns: 15 }
  (data (i32.const 0x100) "\0e\00\00\00traffic.routes\01\00\01\00\00\00\40\00\0f\00\00\00\00\00\00\00")
  (global $calls (mut i32) (i32.const 0))
  (global $cursor (mut i32) (i32.const 0))
  (global $cancelled (mut i64) (i64.const 0))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register") (call $declare (i32.const 6) (i32.const 0x100) (i32.const 34)))
  (func (export "mod_abi") (result i32) (i32.const 2))
  (func (export "mod_inbox") (result i64) (i64.const 0x0001000000010000))
  (func $reply (param $op i32) (param $len i32) (result i64)
    (memory.copy (i32.const 0x20000) (i32.const 0x10000) (i32.const 68))
    (i32.store16 (i32.const 0x20002) (local.get $op))
    (i32.store (i32.const 0x20038) (i32.const 0))
    (i32.store (i32.const 0x2003C) (i32.const 1))
    (i32.store (i32.const 0x20040) (local.get $len))
    (i64.or (i64.const 0x0002000000000000) (i64.extend_i32_u (i32.add (local.get $len) (i32.const 68)))))
  (func (export "mod_call2") (param $hook i32) (param $len i32) (result i64)
    (local $op i32)
    (global.set $calls (i32.add (global.get $calls) (i32.const 1)))
    (local.set $op (i32.load16_u (i32.const 0x10002)))
    (if (i32.eq (local.get $op) (i32.const 1)) (then
      (i32.store (i32.const 0x20044) (i32.load (i32.const 0x10044)))
      (i64.store (i32.const 0x20048) (i64.const 15))
      (i32.store (i32.const 0x20050) ;;READY
      )
      (return (call $reply (i32.const 0x8001) (i32.const 16)))))
    (if (i32.and (i32.ge_u (local.get $op) (i32.const 2)) (i32.le_u (local.get $op) (i32.const 4))) (then
      (i32.store (i32.const 0x20044) (i32.const 0))
      (i64.store (i32.const 0x20048) (select (i64.load (i32.const 0x10054)) (i64.const 0)
        (i32.eq (local.get $op) (i32.const 4))))
      (return (call $reply (i32.const 0x8003) (i32.const 12)))))
    (if (i32.eq (local.get $op) (i32.const 5)) (then
      (global.set $cursor (i32.add (global.get $cursor) (i32.const 1)))
      (i32.store (i32.const 0x20044) (global.get $cursor))
      (i32.store16 (i32.const 0x20048) (i32.const 0))
      (return (call $reply (i32.const 0x8006) (i32.const 6)))))
    (if (i32.eq (local.get $op) (i32.const 7)) (then
      (global.set $cancelled (i64.load (i32.const 0x10044)))
      (return (i64.const 0))))
    (if (i32.eq (local.get $op) (i32.const 8)) (then
      (return (call $reply (i32.const 0x8008) (i32.const 0)))))
    (unreachable)))"#;

/// The guest with `ready` as the value its `Ready` reports in `workspace_bytes`.
fn guest(ready: &str) -> Vec<u8> {
    wat::parse_str(GUEST.replace(";;READY", ready)).expect("the guest is valid text format")
}

fn factory(wasm: &[u8]) -> ProviderFactory {
    let engine = ProviderEngine::new(Timing::Deterministic).expect("an engine");
    let owner = ModId::new("router").expect("an id");
    ProviderFactory::from_wasm(&engine, wasm, owner, (0, 0), "traffic.routes", 1, SYSTEM, ProviderLimits::default())
        .expect("the provider is admitted")
}

fn open_record() -> OpenRecord {
    OpenRecord {
        system: SYSTEM,
        slot_major: 1,
        schema: 1,
        cell_shift: 8,
        epoch: 1,
        columns: 15,
        max_requests: 32,
        max_path_edges: 16_384,
        page_payload: 61_440,
        reply_pages: 16,
        fuel_per_call: 20_000_000,
        fuel_per_solve: 80_000_000,
        continuations: 16,
        store_bytes: 64 << 20,
    }
}

/// A session opened and given a one-page baseline at graph 17, inputs 4.
fn ready(factory: &ProviderFactory) -> ProviderSession {
    let mut session = factory.open(1).expect("the instance starts");
    session.open(&open_record()).expect("it opens");
    let begin =
        BeginRecord { base_graph: 0, base_inputs: 0, target_graph: 17, target_inputs: 4, pages: 1, baseline: true };
    let mut pages = std::iter::once(PageRecord { kind: PageKind::Topology, page: 0, epoch: 1, body: vec![0, 0] });
    session
        .publish(&begin, &mut pages, &SealRecord { graph: 17, inputs: 4, digest: 0xD16E })
        .expect("the baseline is acknowledged");
    session
}

fn request() -> Vec<RouteRequest> {
    let rect = RouteRect { x1: 1, z1: 1, x2: 1, z2: 1 };
    vec![RouteRequest {
        id: 100,
        leg: 0,
        start: rect.clone(),
        goal: rect,
        start_types: 1,
        allowed_types: 1,
        max_edges: 64,
        travellers: 1,
        purpose: 0,
    }]
}

/// Behaviour: cancelling a pending solve drops it on the host at once and sends the guest one `Cancel` naming the
/// solve's sequence; the guest answers nothing and the session stays usable (a later `Open` reads back the target the
/// guest kept). Why: the contract's `Cancel` drops a pending operation on both sides; a guest never told keeps the
/// staged search of a solve nobody will resume.
#[test]
fn a_cancel_reaches_the_guest_with_the_solves_sequence() {
    let factory = factory(&guest("(i32.wrap_i64 (global.get $cancelled))"));
    let mut session = ready(&factory);
    let mut out = Vec::new();
    let Solve::Pending { sequence, .. } = session.solve((17, 4), &request(), &mut out).expect("pending") else {
        panic!("the guest pends every solve");
    };
    let calls = session.stats().calls;
    session.cancel(sequence);
    assert_eq!(session.pending(), None, "the host drops the solve at once");
    assert_eq!(session.stats().calls, calls + 1, "one Cancel frame went to the guest");
    assert!(!session.is_faulted() && session.has_instance(), "a Cancel answered with nothing is not a fault");
    let ready = session.open(&open_record()).expect("the session is still usable");
    assert_eq!(u64::from(ready.workspace_bytes), sequence, "the guest received the solve's sequence");
}

/// Behaviour: closing a session sends one `Close`, which the guest answers with `Closed` (a bare header), and drops
/// the instance; a later open of the slot starts a new instance whose own call counter starts again. Why: `Close`
/// drops the whole session on both sides, and nothing of a closed instance may serve the next session.
#[test]
fn a_close_reaches_the_guest_and_the_next_open_starts_a_new_instance() {
    let factory = factory(&guest("(global.get $calls)"));
    let session = ready(&factory);
    let before = session.stats().clone();
    assert_eq!(before.calls, 1 + 3, "open, begin, page, seal");
    let closed = session.close();
    assert_eq!(closed.calls, before.calls + 1, "one Close frame went to the guest");
    assert_eq!(closed.bytes_out, before.bytes_out + 68, "the guest answered Closed, a header without a payload");
    assert_eq!(closed.traps, 0);

    let mut next = factory.open(1).expect("a new instance starts");
    let ready = next.open(&open_record()).expect("it opens");
    assert_eq!(ready.workspace_bytes, 1, "the new instance's first call is this Open");
    assert_eq!(next.stats().instantiations, 1);
}
