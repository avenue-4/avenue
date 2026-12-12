//! The persistent provider instance (contract sections 4 and 6), driven through its public session with small WAT
//! guests. The base guest answers `Ready`, an `Ack` per publish step (the page index, the seal's digest echoed) and
//! `Unreachable` for every request, and counts its calls in the exported global `calls`. Each test swaps one part.

use std::sync::Arc;

use av_mods::provider::{ProviderEngine, ProviderFactory, ProviderFault, ProviderLimits, ProviderSession, Solve};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, ModStatus, Mods, Refused, Timing, run_inline,
};
use avenue_mod_api::provider::schema::{
    BeginRecord, OpenRecord, PageKind, PageRecord, ResultKind, RouteRect, RouteRequest, RouteResult, SealRecord,
};
use avenue_mod_api::{API, Hooks, NativeMod, Registrar};

const SYSTEM: u32 = 0x5157_0001;

/// The base guest; its `Ready` reports the guest's own call count in `workspace_bytes`. `;;SEALED` (the digest a
/// seal is acknowledged with), `;;IMPORTS`, `;;REGISTER`, `;;ABI`, `;;SOLVE` (runs first for Solve and Continue), `;;PROGRESS`
/// (after the Solve payload is saved) and `;;FIXUP` (edits the results reply before it is returned) are replaced.
const BASE: &str = r#"(module
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  ;;IMPORTS
  (memory (export "memory") 4)
  ;; ProviderDecl { slot: "traffic.routes", major: 1, contract: 1, workspace_bytes: WORKSPACE, columns: 15 }
  (data (i32.const 0x100) "\0e\00\00\00traffic.routes\01\00\01\00;;WORKSPACE\0f\00\00\00\00\00\00\00")
  (global $calls (export "calls") (mut i32) (i32.const 0))
  (global $pages (mut i32) (i32.const 0))
  (global $cursor (mut i32) (i32.const 0))
  (global $gen0 (mut i64) (i64.const 0))
  (global $seq0 (mut i64) (i64.const 0))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register") ;;REGISTER
  )
  (func (export "mod_abi") (result i32) ;;ABI
  )
  (func (export "mod_inbox") (result i64) (i64.const 0x0001000000010000))
  (func $reply (param $op i32) (param $len i32) (result i64)
    (memory.copy (i32.const 0x20000) (i32.const 0x10000) (i32.const 68))
    (i32.store16 (i32.const 0x20002) (local.get $op))
    (i32.store (i32.const 0x20038) (i32.const 0))
    (i32.store (i32.const 0x2003C) (i32.const 1))
    (i32.store (i32.const 0x20040) (local.get $len))
    (i64.or (i64.const 0x0002000000000000) (i64.extend_i32_u (i32.add (local.get $len) (i32.const 68)))))
  (func $pending (result i64)
    (global.set $cursor (i32.add (global.get $cursor) (i32.const 1)))
    (i32.store (i32.const 0x20044) (global.get $cursor))
    (i32.store16 (i32.const 0x20048) (i32.const 0))
    (call $reply (i32.const 0x8006) (i32.const 6)))
  (func (export "mod_call2") (param $hook i32) (param $len i32) (result i64)
    (local $op i32) (local $n i32) (local $i i32) (local $packed i64)
    (global.set $calls (i32.add (global.get $calls) (i32.const 1)))
    (local.set $op (i32.load16_u (i32.const 0x10002)))
    (if (i32.eq (local.get $op) (i32.const 1)) (then
      (if (i64.eqz (global.get $gen0)) (then (global.set $gen0 (i64.load (i32.const 0x10010)))))
      (i32.store (i32.const 0x20044) (i32.load (i32.const 0x10044)))
      (i64.store (i32.const 0x20048) (i64.const 15))
      (i32.store (i32.const 0x20050) (global.get $calls))
      (return (call $reply (i32.const 0x8001) (i32.const 16)))))
    (if (i32.eq (local.get $op) (i32.const 2)) (then
      (global.set $pages (i32.const 0))
      (i32.store (i32.const 0x20044) (i32.const 0))
      (i64.store (i32.const 0x20048) (i64.const 0))
      (return (call $reply (i32.const 0x8003) (i32.const 12)))))
    (if (i32.eq (local.get $op) (i32.const 3)) (then
      (i32.store (i32.const 0x20044) (global.get $pages))
      (i64.store (i32.const 0x20048) (i64.const 0))
      (global.set $pages (i32.add (global.get $pages) (i32.const 1)))
      (return (call $reply (i32.const 0x8003) (i32.const 12)))))
    (if (i32.eq (local.get $op) (i32.const 4)) (then
      (i32.store (i32.const 0x20044) (i32.const 0))
      (i64.store (i32.const 0x20048) ;;SEALED
      )
      (return (call $reply (i32.const 0x8003) (i32.const 12)))))
    (if (i32.eq (local.get $op) (i32.const 8)) (then
      (return (call $reply (i32.const 0x8008) (i32.const 0)))))
    ;;SOLVE
    (if (i32.eq (local.get $op) (i32.const 5)) (then
      (memory.copy (i32.const 0x30000) (i32.const 0x10044) (i32.load (i32.const 0x10040)))))
    ;;PROGRESS
    (local.set $n (i32.load (i32.const 0x30000)))
    (i32.store (i32.const 0x20044) (local.get $n))
    (local.set $i (i32.const 0))
    (block $done (loop $each
      (br_if $done (i32.ge_u (local.get $i) (local.get $n)))
      (i64.store (i32.add (i32.const 0x20048) (i32.mul (local.get $i) (i32.const 13)))
        (i64.load (i32.add (i32.const 0x30004) (i32.mul (local.get $i) (i32.const 38)))))
      (i32.store8 (i32.add (i32.const 0x20050) (i32.mul (local.get $i) (i32.const 13))) (i32.const 1))
      (i32.store (i32.add (i32.const 0x20051) (i32.mul (local.get $i) (i32.const 13))) (i32.const 0))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $each)))
    (local.set $packed (call $reply (i32.const 0x8005) (i32.add (i32.const 4) (i32.mul (local.get $n) (i32.const 13)))))
    ;;FIXUP
    (local.get $packed)))"#;

const DECLARES: &str = "(call $declare (i32.const 6) (i32.const 0x100) (i32.const 34))";
/// 4 MiB, little-endian, as WAT string escapes.
const WORKSPACE_4MIB: &str = "\\00\\00\\40\\00";

/// The base guest with `edits` applied over the defaults (it declares its provider and speaks ABI v2).
fn wat(edits: &[(&str, &str)]) -> Vec<u8> {
    let mut text = BASE.to_owned();
    for (mark, with) in edits {
        text = text.replace(mark, with);
    }
    let defaults = [
        (";;REGISTER", DECLARES),
        (";;ABI", "(i32.const 2)"),
        (";;WORKSPACE", WORKSPACE_4MIB),
        (";;SEALED", "(i64.load (i32.const 0x10054))"),
    ];
    for (mark, with) in defaults {
        text = text.replace(mark, with);
    }
    wat::parse_str(&text).expect("the guest is valid text format")
}

fn owner() -> ModId {
    ModId::new("router").expect("an id")
}

fn factory_with(wasm: &[u8], timing: Timing, limits: ProviderLimits) -> Result<ProviderFactory, ProviderFault> {
    let engine = ProviderEngine::new(timing)?;
    ProviderFactory::from_wasm(&engine, wasm, owner(), (0, 0), "traffic.routes", 1, SYSTEM, limits)
}

fn admitted(wasm: &[u8]) -> ProviderFactory {
    factory_with(wasm, Timing::Deterministic, ProviderLimits::default()).expect("the provider is admitted")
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

/// Publishes an update of `pages` pages from `base` to `target` with seal digest `digest`.
fn publish(
    session: &mut ProviderSession,
    base: Option<(u64, u64)>,
    target: (u64, u64),
    pages: u32,
) -> Result<(), ProviderFault> {
    let begin = BeginRecord {
        base_graph: base.map_or(0, |b| b.0),
        base_inputs: base.map_or(0, |b| b.1),
        target_graph: target.0,
        target_inputs: target.1,
        pages,
        baseline: base.is_none(),
    };
    let mut pages = (0..pages).map(|page| PageRecord { kind: PageKind::Topology, page, epoch: 1, body: vec![0, 0] });
    session.publish(&begin, &mut pages, &SealRecord { graph: target.0, inputs: target.1, digest: 0xD16E })
}

/// A session opened and given a baseline at graph 17, inputs 4.
fn ready(factory: &ProviderFactory) -> ProviderSession {
    let mut session = factory.open(1).expect("the instance starts");
    session.open(&open_record()).expect("it opens");
    publish(&mut session, None, (17, 4), 2).expect("the baseline is acknowledged");
    session
}

fn requests(n: u64) -> Vec<RouteRequest> {
    let rect = RouteRect { x1: 1, z1: 1, x2: 1, z2: 1 };
    (0..n)
        .map(|i| RouteRequest {
            id: 100 + i,
            leg: 0,
            start: rect.clone(),
            goal: rect.clone(),
            start_types: 1,
            allowed_types: 1,
            max_edges: 64,
            travellers: 1,
            purpose: 0,
        })
        .collect()
}

fn solve(session: &mut ProviderSession, n: u64) -> Result<Vec<RouteResult>, ProviderFault> {
    let mut out = Vec::new();
    session.solve_all((17, 4), &requests(n), &mut out)?;
    Ok(out)
}

/// Behaviour: one instantiation serves an open, three publishes and five solves; the session made 1 + 3 * 4 + 5
/// calls, and the guest's own call counter (which never resets) saw every one of them. Why: the instance is
/// persistent (contract section 4); re-instantiating per call or per pass would drop its graph and its workspace.
#[test]
fn one_instantiation_serves_many_passes() {
    let factory = admitted(&wat(&[]));
    let mut session = ready(&factory);
    publish(&mut session, Some((17, 4)), (17, 5), 2).expect("a delta");
    publish(&mut session, Some((17, 5)), (18, 5), 2).expect("a delta");
    let mut out = Vec::new();
    for _ in 0..5 {
        session.solve_all((18, 5), &requests(3), &mut out).expect("answered");
    }
    assert_eq!(out.len(), 15);
    assert!(out.iter().all(|result| result.kind == ResultKind::Unreachable && result.edges.is_empty()));
    let stats = session.stats().clone();
    assert_eq!(stats.instantiations, 1);
    assert_eq!(stats.calls, 1 + 3 * 4 + 5);
    assert_eq!(stats.pages, 6);
    assert_eq!(stats.results, 15);
    assert!(stats.bytes_in > 0 && stats.bytes_out > 0 && stats.fuel > 0);
    assert_eq!(session.revision(), Some((18, 5)));
    let diagnostics = session.diagnostics();
    assert_eq!(diagnostics.owner, owner());
    assert_eq!((diagnostics.slot.as_str(), diagnostics.major, diagnostics.system), ("traffic.routes", 1, SYSTEM));
    assert_eq!(diagnostics.revision, Some((18, 5)));
    assert_eq!(diagnostics.state, "idle");
    assert!(diagnostics.activated_at.is_some_and(|at| at <= 1 + 3 * 4), "activated at the last seal");
    assert_eq!(diagnostics.last_fault, None);
}

/// Behaviour: the guest's own call counter, read from the `Ready` of a second open, equals every call the host
/// made after many passes. Why: no call went to another instance, and the instance's state was never reset.
#[test]
fn the_guest_counter_never_resets() {
    let factory = admitted(&wat(&[]));
    let mut session = ready(&factory);
    for _ in 0..4 {
        solve(&mut session, 1).expect("answered");
    }
    let ready = session.open(&open_record()).expect("opened again");
    assert_eq!(u64::from(ready.workspace_bytes), session.stats().calls, "the guest saw every call");
    assert_eq!(session.stats().calls, 1 + 4 + 4 + 1);
}

/// One malformed results reply per rule; each is refused before its payload is used, closes the instance and
/// leaves the session faulted. Why: an invalid reply must never be decoded into results (contract section 4).
#[test]
fn malformed_frames_are_refused_before_decoding() {
    let cases: [(&str, &str); 12] = [
        (
            "(i32.store (i32.const 0x20040) (i32.add (i32.load (i32.const 0x20040)) (i32.const 1)))",
            "the payload length passes the end of the reply",
        ),
        (
            "(i32.store (i32.const 0x20040) (i32.add (i32.load (i32.const 0x20040)) (i32.const 1)))
          (local.set $packed (i64.add (local.get $packed) (i64.const 1)))",
            "bytes trail the payload",
        ),
        ("(local.set $packed (i64.add (local.get $packed) (i64.const 1)))", "bytes follow the last part"),
        ("(i32.store (i32.const 0x20038) (i32.const 1))", "the part is outside its count"),
        ("(i32.store (i32.const 0x2003C) (i32.const 17))", "the part count is outside 1 to 16"),
        ("(i32.store16 (i32.const 0x20000) (i32.const 2))", "the envelope version is not 1"),
        ("(i32.store (i32.const 0x20004) (i32.const 1))", "a reserved flag is set"),
        ("(i32.store16 (i32.const 0x20002) (i32.const 5))", "the reply carries a request operation"),
        (
            "(i64.store (i32.const 0x20018) (i64.add (i64.load (i32.const 0x20018)) (i64.const 1)))",
            "the sequence is not echoed",
        ),
        (
            "(i64.store (i32.const 0x20020) (i64.add (i64.load (i32.const 0x20020)) (i64.const 1)))",
            "the graph revision is not echoed",
        ),
        (
            "(i32.store (i32.const 0x20038) (i32.const 1)) (i32.store (i32.const 0x2003C) (i32.const 2))",
            "the parts are out of order",
        ),
        ("(i32.store (i32.const 0x20051) (i32.const 16385))", "a list is over its cap"),
    ];
    for (fixup, why) in cases {
        let factory = admitted(&wat(&[(";;FIXUP", fixup)]));
        let mut session = ready(&factory);
        let error = solve(&mut session, 2).expect_err(why);
        assert_eq!(error, ProviderFault::Malformed { op: "solve", why }, "{fixup}");
        assert!(session.is_faulted(), "{why}: the session is faulted");
        assert!(!session.has_instance(), "{why}: the instance is gone");
        assert_eq!(session.stats().traps, 1);
        assert_eq!(session.stats().results, 0, "{why}: no result was taken");
        assert!(matches!(solve(&mut session, 1), Err(ProviderFault::WrongState { .. })), "only a rebuild leaves it");
    }
}

/// Behaviour: a solver calling `command`, `rand`, `spawn_job`, `query` or `view` traps at that call with
/// `ForbiddenImport(name)`, and the trap is counted. Why: a provider has no side effects and no world queries, even
/// when its module has those rights on the game thread (contract section 4).
#[test]
fn forbidden_imports_trap_in_a_provider() {
    let cases = [
        ("command", "(param i32 i32)", "(call $f (i32.const 0) (i32.const 0))"),
        ("rand", "(result i32)", "(drop (call $f))"),
        (
            "spawn_job",
            "(param i32 i32 i32 i32) (result i32)",
            "(drop (call $f (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)))",
        ),
        ("query", "(param i32 i32) (result i32)", "(drop (call $f (i32.const 0) (i32.const 0)))"),
        ("view", "(param i32 i32 i32) (result i32)", "(drop (call $f (i32.const 0) (i32.const 0) (i32.const 0)))"),
    ];
    for (name, signature, call) in cases {
        let import = format!("(import \"host\" \"{name}\" (func $f {signature}))");
        let factory = admitted(&wat(&[(";;IMPORTS", &import), (";;SOLVE", call)]));
        let mut session = ready(&factory);
        assert_eq!(solve(&mut session, 1), Err(ProviderFault::ForbiddenImport(name.to_owned())), "{name}");
        assert!(session.is_faulted() && !session.has_instance());
        assert_eq!(session.stats().traps, 1);
    }
}

/// Behaviour: an import the host does not offer at all refuses the module before it starts. Why: the provider
/// linker defines only the host's own import names.
#[test]
fn an_unknown_import_refuses_the_module() {
    let wasm = wat(&[(";;IMPORTS", "(import \"host\" \"teleport\" (func $f))")]);
    assert!(matches!(
        factory_with(&wasm, Timing::Deterministic, ProviderLimits::default()),
        Err(ProviderFault::Start(_))
    ));
}

/// Behaviour: a trap in a solve faults the session and drops the instance; a rebuild makes a second instance whose
/// state starts over (its call counter is fresh), and the session serves again after a new open and baseline.
/// Why: a trap discards the instance and any unfinished work; the last committed revision is the host's to resend.
#[test]
fn a_trap_closes_the_instance_and_reopen_is_clean() {
    let factory = admitted(&wat(&[(
        ";;PROGRESS",
        "(if (i32.eq (i32.load (i32.const 0x30004)) (i32.const 999)) (then unreachable))",
    )]));
    let mut session = ready(&factory);
    let mut out = Vec::new();
    let bad = RouteRequest { id: 999, ..requests(1)[0].clone() };
    let error = session.solve((17, 4), &[bad], &mut out).expect_err("it traps");
    assert!(matches!(error, ProviderFault::Trap(_)), "{error:?}");
    assert!(out.is_empty(), "nothing of the trapped solve is kept");
    assert!(session.is_faulted() && !session.has_instance());
    assert_eq!(session.revision(), None, "the unfinished state is dropped");
    session.rebuild().expect("a fresh instance");
    assert_eq!(session.stats().instantiations, 2);
    assert_eq!(session.stats().rebuilds, 1);
    let ready = session.open(&open_record()).expect("it opens again");
    assert_eq!(ready.workspace_bytes, 1, "the new instance counts from zero");
    publish(&mut session, None, (17, 4), 2).expect("one baseline");
    assert_eq!(solve(&mut session, 2).expect("it serves").len(), 2);
}

/// Behaviour: a spinning solver stops at the per-call fuel; a solver that stays pending stops at the continuation
/// cap on its seventeenth call; a solver spending a lot per continuation stops when the solve passes its fuel total.
/// Why: contract section 6 bounds a call (20 M), a solve (80 M) and its continuations (16), first limit wins.
#[test]
fn fuel_limits_per_call_and_per_solve() {
    let factory = admitted(&wat(&[(";;SOLVE", "(loop $spin (br $spin))")]));
    let mut session = ready(&factory);
    let before = session.stats().fuel;
    assert_eq!(solve(&mut session, 1), Err(ProviderFault::Fuel { op: "solve" }));
    assert_eq!(session.stats().fuel - before, 20_000_000, "exactly the per-call fuel was spent");

    let factory = admitted(&wat(&[(";;PROGRESS", "(return (call $pending))")]));
    let mut session = ready(&factory);
    let before = session.stats().calls;
    assert_eq!(solve(&mut session, 1), Err(ProviderFault::TooManyContinuations));
    assert_eq!(session.stats().calls - before, 17, "one solve and sixteen continuations");

    // About 5 M fuel per call: a loop of a million turns.
    let burn = "(local.set $i (i32.const 1000000)) (loop $burn (local.set $i (i32.sub (local.get $i) (i32.const 1))) (br_if $burn (local.get $i))) (return (call $pending))";
    let factory = admitted(&wat(&[(";;PROGRESS", burn)]));
    let mut session = ready(&factory);
    let (calls, fuel) = (session.stats().calls, session.stats().fuel);
    let mut out = Vec::new();
    let mut progress = session.solve((17, 4), &requests(1), &mut out).expect("pending");
    let per_call = session.stats().fuel - fuel;
    let error = loop {
        match progress {
            Solve::Pending { .. } => match session.resume(&mut out) {
                Ok(next) => progress = next,
                Err(error) => break error,
            },
            Solve::Done => panic!("it never finishes"),
        }
    };
    assert_eq!(error, ProviderFault::Fuel { op: "continue" });
    assert_eq!(session.stats().fuel - fuel, 80_000_000, "the solve spent exactly its total");
    let expected_calls = 80_000_000_u64.div_ceil(per_call);
    assert_eq!(session.stats().calls - calls, expected_calls, "{per_call} fuel per call");
    assert!(expected_calls < 17, "the fuel total is the first limit");
}

/// Behaviour: in play, a call that never ends and has fuel to spare is cut by the epoch watchdog, a visible fault.
/// Why: the live watchdog is kept for provider calls (contract section 6, "Latency").
#[test]
fn the_play_watchdog_cuts_a_call() {
    let limits = ProviderLimits {
        fuel_per_call: u64::MAX / 4,
        fuel_per_solve: u64::MAX / 2,
        deadline_ticks: 2,
        ..ProviderLimits::default()
    };
    let factory =
        factory_with(&wat(&[(";;SOLVE", "(loop $spin (br $spin))")]), Timing::Play, limits).expect("admitted");
    let mut session = ready(&factory);
    assert_eq!(solve(&mut session, 1), Err(ProviderFault::Watchdog));
    assert!(session.is_faulted());
}

/// Behaviour: a reply echoing a retired generation of the session is stale (counted, no results, the session stays
/// usable); the late results of a cancelled solve are stale too, and the session stays idle. Why: stale replies are
/// dropped, never applied, and are not a reason to close the instance (contract section 6, failure matrix).
#[test]
fn stale_and_cancelled_replies_are_dropped() {
    let factory = admitted(&wat(&[(";;FIXUP", "(i64.store (i32.const 0x20010) (global.get $gen0))")]));
    let mut session = ready(&factory);
    assert_eq!(solve(&mut session, 1).expect("the first generation answers").len(), 1);
    session.open(&open_record()).expect("opened again under a new generation");
    publish(&mut session, None, (17, 4), 2).expect("one baseline");
    let mut out = Vec::new();
    let error = session.solve((17, 4), &requests(1), &mut out).expect_err("stale");
    assert!(matches!(error, ProviderFault::Stale { .. }), "{error:?}");
    assert!(out.is_empty());
    assert_eq!(session.stats().stale_replies, 1);
    assert!(!session.is_faulted() && session.has_instance());
    assert_eq!(session.state(), "idle");

    let late = "(if (i64.eqz (global.get $seq0)) (then (global.set $seq0 (i64.load (i32.const 0x10018))) (return (call $pending))))";
    let factory =
        admitted(&wat(&[(";;PROGRESS", late), (";;FIXUP", "(i64.store (i32.const 0x20018) (global.get $seq0))")]));
    let mut session = ready(&factory);
    let mut out = Vec::new();
    let Solve::Pending { sequence, .. } = session.solve((17, 4), &requests(1), &mut out).expect("pending") else {
        panic!("the first solve pends");
    };
    session.cancel(sequence);
    assert_eq!(session.pending(), None, "the host drops the solve at once");
    let error = session.solve((17, 4), &requests(1), &mut out).expect_err("the late answer is stale");
    // The guest was told with a `Cancel` under the next sequence, so the new solve has the one after it.
    assert_eq!(error, ProviderFault::Stale { expected: sequence + 2, got: sequence });
    assert!(out.is_empty());
    assert_eq!(session.stats().stale_replies, 1);
    assert_eq!(session.state(), "idle");
    assert!(session.has_instance());
}

/// Behaviour: a solve against a revision the guest has not acknowledged is refused as stale before any call.
/// Why: a solve pins the acknowledged revision; never search a mixture of old and new pages.
#[test]
fn a_solve_on_an_unacknowledged_revision_is_stale() {
    let factory = admitted(&wat(&[]));
    let mut session = ready(&factory);
    let calls = session.stats().calls;
    let mut out = Vec::new();
    assert_eq!(session.solve((18, 4), &requests(1), &mut out), Err(ProviderFault::Stale { expected: 17, got: 18 }));
    assert_eq!(session.solve((17, 5), &requests(1), &mut out), Err(ProviderFault::Stale { expected: 4, got: 5 }));
    assert_eq!(session.stats().calls, calls, "no call was made");
}

/// Behaviour: a pending solve stays in the session with its cursor while the owner does other work, and resumes to
/// one result per request later; one solve is in flight at a time. Why: backpressure keeps a required request at
/// the producer with its cursor, never dropping it and never calling back into the game thread (contract section 6).
#[test]
fn a_pending_solve_waits_with_its_cursor() {
    let factory = admitted(&wat(&[(
        ";;PROGRESS",
        "(if (i32.eq (local.get $op) (i32.const 5)) (then (return (call $pending))))",
    )]));
    let mut session = ready(&factory);
    let mut out = Vec::new();
    let progress = session.solve((17, 4), &requests(3), &mut out).expect("pending");
    let Solve::Pending { sequence, cursor } = progress else { panic!("it pends") };
    assert_eq!(session.pending(), Some((sequence, cursor)));
    assert!(out.is_empty());
    assert!(matches!(session.solve((17, 4), &requests(1), &mut out), Err(ProviderFault::WrongState { .. })));
    assert!(matches!(publish(&mut session, Some((17, 4)), (17, 5), 1), Err(ProviderFault::WrongState { .. })));
    assert_eq!(session.resume(&mut out), Ok(Solve::Done));
    assert_eq!(out.iter().map(|r| r.request).collect::<Vec<_>>(), [100, 101, 102]);
    assert_eq!(session.pending(), None);
}

/// Behaviour: the cache key changes with the city generation and the owner's load; after a live reload of the
/// owner, the old factory refuses to open (`StaleOwner`). Why: an instance is keyed by package generation, city
/// generation and slot (contract section 4); a reload must never reuse a session of the previous load.
#[test]
fn cache_key_follows_package_and_city() {
    let wasm = wat(&[]);
    let engine = ProviderEngine::new(Timing::Deterministic).expect("an engine");
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_owner(dir.path());
    let key = mods.key_of("router").expect("the owner is loaded");
    let factory = ProviderFactory::from_wasm(
        &engine,
        &wasm,
        owner(),
        (key.slot(), key.generation()),
        "traffic.routes",
        1,
        SYSTEM,
        ProviderLimits::default(),
    )
    .expect("admitted");
    assert_ne!(factory.cache_key(1), factory.cache_key(2), "a new city generation is a new key");
    assert_eq!(factory.cache_key(1), factory.cache_key(1));
    assert!(factory.is_current(&mods));
    assert!(factory.open_current(&mods, 1).is_ok());
    mods.reload_live("router").expect("reloaded live");
    assert!(!factory.is_current(&mods));
    assert_eq!(factory.open_current(&mods, 1).err(), Some(ProviderFault::StaleOwner));
    let other = ProviderFactory::from_wasm(
        &engine,
        &wasm,
        owner(),
        (key.slot(), key.generation() + 1),
        "traffic.routes",
        1,
        SYSTEM,
        ProviderLimits::default(),
    )
    .expect("admitted");
    assert_ne!(other.cache_key(1), factory.cache_key(1), "another load is another key");
    let changed = wat(&[(";;SOLVE", "(nop)")]);
    let changed = ProviderFactory::from_wasm(
        &engine,
        &changed,
        owner(),
        (key.slot(), key.generation()),
        "traffic.routes",
        1,
        SYSTEM,
        ProviderLimits::default(),
    )
    .expect("admitted");
    assert_ne!(changed.cache_key(1), factory.cache_key(1), "other module bytes are another key");
}

const ROUTER: &str = "id = \"router\"\nname = \"router\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = []\n[native]\nbuild = \"test\"\n";

struct Router;

impl Hooks for Router {
    fn register(&self, _r: &mut dyn Registrar) {}
}

fn router() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Router) } }
}

/// A host with the native mod `router` loaded and on, so it can be reloaded live.
fn load_owner(dir: &std::path::Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_trusted("router@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: ROUTER, entry: router }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    mods.set_enabled("router", true).expect("saved");
    mods.enable_live("router").expect("enabled live");
    mods
}

/// Behaviour: a guest answering nothing to a solve is a fault, not "no routes". Why: empty replies are refused for
/// required operations (contract section 4); legacy notices keep their empty meaning.
#[test]
fn empty_reply_is_a_fault_for_required_ops() {
    let factory = admitted(&wat(&[(";;SOLVE", "(return (i64.const 0))")]));
    let mut session = ready(&factory);
    assert_eq!(solve(&mut session, 1), Err(ProviderFault::EmptyReply { op: "solve" }));
    assert!(session.is_faulted() && !session.has_instance());
}

/// Behaviour: a guest that does not speak ABI v2 is refused (`ProviderNeedsAbiV2`); a module that never declares its
/// provider is refused; a declared workspace over the store is refused with needed and available bytes, and so is a
/// projection that does not fit beside it (`ProviderAdmission`). Why: refuse admission before claiming the slot.
#[test]
fn admission_refusals_are_typed() {
    let v1 = wat(&[(";;ABI", "(i32.const 1)")]);
    assert_eq!(
        factory_with(&v1, Timing::Deterministic, ProviderLimits::default()).err(),
        Some(ProviderFault::NeedsAbiV2 { found: 1 })
    );
    let silent = wat(&[(";;REGISTER", "")]);
    assert_eq!(
        factory_with(&silent, Timing::Deterministic, ProviderLimits::default()).err(),
        Some(ProviderFault::NotDeclared { slot: "traffic.routes".to_owned(), major: 1 })
    );
    let huge = wat(&[(";;WORKSPACE", "\\00\\00\\00\\05")]);
    assert_eq!(
        factory_with(&huge, Timing::Deterministic, ProviderLimits::default()).err(),
        Some(ProviderFault::AdmissionRefused { needed: 0x0500_0000, available: 64 << 20 })
    );
    let factory = admitted(&wat(&[]));
    assert_eq!(factory.declaration().workspace_bytes, 4 << 20);
    assert_eq!(factory.admit(60 << 20), Ok(()));
    assert_eq!(
        factory.admit((60 << 20) + 1),
        Err(ProviderFault::AdmissionRefused { needed: (64 << 20) + 1, available: 64 << 20 })
    );
}

/// Behaviour: a refused update (a seal whose digest is not the host's) leaves the last acknowledged revision
/// inactive and the session needing a baseline: a delta is refused until one baseline after a re-open. Why: never
/// search a mixture of old and new pages; rebuild once from host data (contract section 4, items 3 and 4).
#[test]
fn a_refused_update_needs_one_baseline() {
    let lying = "(select (i64.const 0xBAD) (i64.load (i32.const 0x10054)) (i64.eq (i64.load (i32.const 0x10020)) (i64.const 18)))";
    let factory = admitted(&wat(&[(";;SEALED", lying)]));
    let mut session = ready(&factory);
    let error = publish(&mut session, Some((17, 4)), (18, 4), 1).expect_err("the digest differs");
    assert_eq!(error, ProviderFault::DigestMismatch { expected: 0xD16E, got: 0xBAD });
    assert_eq!(session.revision(), None);
    assert_eq!(session.state(), "needs-baseline");
    assert!(matches!(publish(&mut session, Some((17, 4)), (18, 4), 1), Err(ProviderFault::WrongState { .. })));
    assert!(session.has_instance(), "a refused update does not close the instance");
}

/// Behaviour: a session and a factory are `Send`, and a session moved to another thread opens, publishes and solves
/// there. Why: the owner creates and drops the instance on its own thread (contract section 4); the session holds
/// no game handle.
#[test]
fn a_provider_session_is_send_and_holds_no_game_handle() {
    fn assert_send<T: Send>() {}
    assert_send::<ProviderSession>();
    assert_send::<ProviderFactory>();
    let factory = Arc::new(admitted(&wat(&[])));
    let worker = std::thread::spawn({
        let factory = Arc::clone(&factory);
        move || {
            let mut session = ready(&factory);
            solve(&mut session, 4).map(|out| out.len())
        }
    });
    assert_eq!(worker.join().expect("the worker ran"), Ok(4));
}

/// The exports a hook instance of the same module also needs (the game thread loads it as an ordinary mod).
const HOOK_EXPORTS: &str = r#"(func (export "mod_alloc") (param i32) (result i32) (i32.const 0x38000))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32))"#;

/// The route slot of the game's catalogue, under a test id.
const ROUTES: av_mods::BaseSystem<'static> =
    av_mods::BaseSystem { id: avenue_mod_api::SystemId(SYSTEM), name: "traffic.routes@1" };

/// A module that is both a hook mod replacing `traffic.routes@1` (system "router") and its provider; `provider`
/// says whether it also declares the provider.
fn router_module(provider: bool) -> Vec<u8> {
    let system = [
        avenue_mod_api::wire::to_bytes(&"router".to_owned()),
        avenue_mod_api::wire::to_bytes(&"traffic.routes@1".to_owned()),
    ]
    .concat();
    let data = system.iter().fold(String::new(), |mut text, byte| {
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("\\{byte:02x}"));
        text
    });
    let imports = format!("(data (i32.const 0x200) \"{data}\")");
    let register = format!(
        "(call $declare (i32.const 3) (i32.const 0x200) (i32.const {})) {}",
        system.len(),
        if provider { DECLARES } else { "" }
    );
    let mut text = BASE
        .replace(";;IMPORTS", "")
        .replace("(memory (export \"memory\") 4)", &format!("(memory (export \"memory\") 4) {imports} {HOOK_EXPORTS}"));
    text = text.replace(";;REGISTER", &register);
    wat_text(&text)
}

fn wat_text(text: &str) -> Vec<u8> {
    let defaults =
        [(";;ABI", "(i32.const 2)"), (";;WORKSPACE", WORKSPACE_4MIB), (";;SEALED", "(i64.load (i32.const 0x10054))")];
    let mut text = text.to_owned();
    for (mark, with) in defaults {
        text = text.replace(mark, with);
    }
    wat::parse_str(&text).expect("the guest is valid text format")
}

/// Writes the package of the wasm mod `id` (API 1.3) that replaces the route slot with its grant and provider row.
fn router_package(dir: &std::path::Path, id: &str, code: &[u8]) {
    use std::io::Write as _;
    let mods_dir = crate::support::paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\ncapabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"router\"\nreplaces = \"traffic.routes@1\"\n"
    );
    let file =
        std::fs::File::create(mods_dir.join(format!("{id}.{}", av_mods::names::PACKAGE_EXTENSION))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(av_mods::names::MANIFEST_FILE, manifest.as_bytes()), (av_mods::names::WASM_FILE, code)] {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// Behaviour: the wasm mod that holds `traffic.routes@1` gives the route provider factory, which serves a solve; a
/// module whose manifest names a provider it never declared (`DECLARE_PROVIDER`) is refused at boot
/// (`ProviderMismatch`), holds no slot and gives no provider. Why: the provider is the package bound to the slot
/// (contract section 3), and a manifest provider row without the module's declaration must not run.
#[test]
fn the_slot_holder_gives_the_route_provider() {
    let engine = ProviderEngine::new(Timing::Deterministic).expect("an engine");
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &router_module(true));
    let mut mods = crate::support::load(dir.path(), Vec::new(), &["router"], Timing::Deterministic);
    assert!(mods.route_provider(&engine, "traffic.routes", 1, ProviderLimits::default()).is_none(), "not bound yet");
    mods.bind_systems(&[ROUTES]);
    assert!(mods.replaces(ROUTES.id), "{:?}", mods.problems());
    let factory = mods
        .route_provider(&engine, "traffic.routes", 1, ProviderLimits::default())
        .expect("the slot is held")
        .expect("the holder is admitted");
    assert!(factory.is_current(&mods));
    assert_eq!(factory.cache_key(1).system, SYSTEM);
    assert_eq!(factory.cache_key(1).owner, owner());
    let mut session = ready(&factory);
    assert_eq!(solve(&mut session, 2).expect("answered").len(), 2);
    assert!(mods.route_provider(&engine, "traffic.routes", 2, ProviderLimits::default()).is_none(), "another major");

    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &router_module(false));
    let mut mods = crate::support::load(dir.path(), Vec::new(), &["router"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    let refused = Refused::ProviderMismatch { name: "router".to_owned(), replaces: "traffic.routes@1".to_owned() };
    let status = mods.rows().into_iter().find(|row| row.id.as_str() == "router").expect("the row exists").status;
    assert_eq!(status, ModStatus::Refused(refused));
    assert!(!mods.replaces(ROUTES.id), "a refused module holds no slot");
    assert!(mods.route_provider(&engine, "traffic.routes", 1, ProviderLimits::default()).is_none());
}

/// Builds `tests/fixtures/provider-guest` for wasm32 (debug profile) into `target/provider-guest`.
fn build_provider_guest() -> Vec<u8> {
    let _build = crate::PROVIDER_GUEST_BUILD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let target = std::path::Path::new("../../target/provider-guest");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let manifest = "tests/fixtures/provider-guest/Cargo.toml";
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path", manifest])
        .arg("--target-dir")
        .arg(target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the provider guest builds");
    std::fs::read(target.join("wasm32-unknown-unknown/debug/provider_guest.wasm")).expect("the wasm file is there")
}

/// A corridor of four type-0 cells (0,0)..(0,3) in tile 0, each but the last leaving by +z, every cell costing 1000.
fn corridor() -> (Vec<PageRecord>, u64) {
    use avenue_mod_api::provider::graph::{projection_digest, tile_digest};
    let mut topology = 4u16.to_le_bytes().to_vec();
    for z in 0..4u8 {
        topology.push(z);
        topology.extend(1u16.to_le_bytes());
        topology.extend(if z < 3 { 0x8888u16 } else { 0 }.to_le_bytes());
        topology.push(0);
    }
    let mut dynamic = 4u16.to_le_bytes().to_vec();
    for z in 0..4u8 {
        dynamic.extend([z, 0]);
        dynamic.extend(1000u32.to_le_bytes());
    }
    dynamic.extend(0u16.to_le_bytes());
    let digest = projection_digest([(&0u32, &tile_digest(&topology)), (&0u32, &tile_digest(&dynamic))]);
    let pages = vec![
        PageRecord { kind: PageKind::Topology, page: 0, epoch: 1, body: topology },
        PageRecord { kind: PageKind::Dynamic, page: 0, epoch: 1, body: dynamic },
    ];
    (pages, digest)
}

/// Behaviour: a Rust guest built with the SDK's provider factory (`export!(Router, provider = Routes)`) is admitted
/// with its declaration, opens, takes a two-page baseline, checks the seal's digest, and answers a solve with the
/// legal path through the published corridor and `Unreachable` against its one-way direction. Why: the SDK, the
/// guest driver and the host session agree on every byte of the contract (packet 4B exit).
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn compiled_rust_provider_round_trip() {
    let wasm = build_provider_guest();
    let factory = admitted(&wasm);
    assert_eq!(factory.declaration().workspace_bytes, 4 << 20);
    assert_eq!(factory.declaration().columns, 0b1111);
    let mut session = factory.open(7).expect("the instance starts");
    let ready = session.open(&open_record()).expect("it opens");
    assert_eq!((ready.system, ready.columns), (SYSTEM, 0b1111));
    let (pages, digest) = corridor();
    let begin =
        BeginRecord { base_graph: 0, base_inputs: 0, target_graph: 17, target_inputs: 4, pages: 2, baseline: true };
    session
        .publish(&begin, &mut pages.into_iter(), &SealRecord { graph: 17, inputs: 4, digest })
        .expect("the guest seals the host's digest");
    let mut asks = requests(2);
    // A rectangle's four corner cells never count (the native arrival rule), so each end is three cells wide with
    // the corridor cell in the middle.
    asks[0].start = RouteRect { x1: -1, z1: 0, x2: 1, z2: 0 };
    asks[0].goal = RouteRect { x1: -1, z1: 3, x2: 1, z2: 3 };
    asks[1].start = RouteRect { x1: -1, z1: 3, x2: 1, z2: 3 };
    asks[1].goal = RouteRect { x1: -1, z1: 0, x2: 1, z2: 0 };
    let mut out = Vec::new();
    session.solve_all((17, 4), &asks, &mut out).expect("answered");
    assert_eq!(out.len(), 2);
    assert_eq!((out[0].kind, out[0].edges.as_slice()), (ResultKind::Path, [3, 43, 83].as_slice()));
    assert_eq!(out[1].kind, ResultKind::Unreachable);
    assert_eq!(session.stats().instantiations, 1);
    assert_eq!(session.stats().traps, 0);
    let stats = session.close();
    assert_eq!(stats.calls, 1 + 4 + 1 + 1, "open, publish, solve, close");
}
