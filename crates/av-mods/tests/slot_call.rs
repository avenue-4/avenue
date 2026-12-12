//! Light slot calls (API 1.3, `economy.demand@1`): the owner of a light slot gets one typed provider frame on its
//! main instance and nobody else hears of it; an owner that faults pauses the work and keeps its claim, and an
//! unclaimed slot never builds its facts.

use std::cell::Cell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, Session};
use av_mods::site_slots::{SlotAnswer, economy_demand, economy_demand_system};
use av_mods::{ModStatus, Mods, RunState, Timing};
use avenue_mod_api::provider::economy::economy_decl;
use avenue_mod_api::provider::schema::{
    DemandAnswer, DemandBlockAnswer, DemandBlockFacts, DemandModifiersRecord, DemandModifiersReply, ProviderReply,
};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{Command, Hook, LogCommand};
use zip::write::SimpleFileOptions;

use crate::support::{Bare, load, paths};

/// The capabilities every hook of the API needs between them, so the listener may subscribe to all of them.
const HOOK_CAPABILITIES: &str = "[\"traffic\", \"camera\", \"input\", \"sim-read\", \"sim-write\", \"ui\", \
                                 \"resources\", \"world-write\", \"networks\", \"transform-traffic-costs\"]";

/// How the owner guest answers the provider frame.
#[derive(Clone, Copy)]
enum Reply {
    /// [`answer`], echoing the request's header.
    Values,
    /// A delegation.
    Delegate,
    /// [`answer`] with its two demands swapped: a frame that decodes but breaks the slot's rules.
    Swapped,
    /// A trap.
    Trap,
}

fn block(demand: u32) -> DemandBlockFacts {
    DemandBlockFacts { demand, demand_type: demand, tax_avg_milli: 9_000, ..DemandBlockFacts::default() }
}

fn facts() -> DemandModifiersRecord {
    DemandModifiersRecord {
        system: economy_demand_system().0,
        date_day: 730_120,
        neutral_floor_milli: 9_000,
        blocks: vec![block(0x1010), block(0x1020)],
    }
}

fn values(first: u32, second: u32) -> DemandModifiersReply {
    DemandModifiersReply {
        kind: DemandAnswer::Values,
        values: vec![
            DemandBlockAnswer { demand: first, tax_modifier_milli: 1_500, economy_modifier_milli: -250 },
            DemandBlockAnswer { demand: second, tax_modifier_milli: 0, economy_modifier_milli: 800 },
        ],
    }
}

/// The owner's answer to [`facts`].
fn answer() -> DemandModifiersReply {
    values(0x1010, 0x1020)
}

/// Escapes bytes for a WebAssembly text data segment.
fn data(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    })
}

/// A compiled 1.3 guest that replaces `economy.demand@1` with the system `housing` and declares the economy provider
/// (no columns, as the SDK does). On the provider hook it copies the request's 68-byte header into its reply, sets
/// the reply op and payload length, and answers `reply`; every other hook answers nothing.
fn owner_guest(reply: Reply) -> Vec<u8> {
    let system = [to_bytes(&"housing".to_owned()), to_bytes(&"economy.demand@1".to_owned())].concat();
    let provider = to_bytes(&economy_decl());
    let payload = match reply {
        Reply::Values | Reply::Trap => to_bytes(&answer()),
        Reply::Delegate => to_bytes(&DemandModifiersReply { kind: DemandAnswer::Delegate, values: Vec::new() }),
        Reply::Swapped => to_bytes(&values(0x1020, 0x1010)),
    };
    let trap = if matches!(reply, Reply::Trap) { "unreachable" } else { "" };
    let text = format!(
        r#"(module
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{system_data}")
  (data (i32.const 2048) "{provider_data}")
  (data (i32.const 16452) "{payload_data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register")
    (call $declare (i32.const 3) (i32.const 1024) (i32.const {system_len}))
    (call $declare (i32.const 6) (i32.const 2048) (i32.const {provider_len})))
  (func (export "mod_call") (param $hook i32) (param $at i32) (param i32) (result i64)
    (if (i32.ne (local.get $hook) (i32.const {provider_hook})) (then (return (i64.const 0))))
    {trap}
    (memory.copy (i32.const 16384) (local.get $at) (i32.const 68))
    (i32.store16 (i32.const 16386) (i32.const {reply_op}))
    (i32.store (i32.const 16448) (i32.const {payload_len}))
    (i64.or (i64.shl (i64.const 16384) (i64.const 32)) (i64.const {frame_len})))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        system_data = data(&system),
        system_len = system.len(),
        provider_data = data(&provider),
        provider_len = provider.len(),
        payload_data = data(&payload),
        payload_len = payload.len(),
        frame_len = 68 + payload.len(),
        provider_hook = Hook::Provider.wire_id(),
        reply_op = ProviderReply::DemandModifiers.tag(),
    );
    wat::parse_str(text).expect("valid text")
}

/// A compiled guest subscribed to every hook a mod may subscribe to, that logs `heard <hook>` on every call.
fn listener_guest() -> Vec<u8> {
    let subscriptions: String = Hook::ALL
        .into_iter()
        .filter(|hook| hook.is_subscribable())
        .map(|hook| format!("(call $subscribe (i32.const {}))\n", hook.wire_id()))
        .collect();
    let log = to_bytes(&Command::Log(LogCommand::Info("heard".to_owned())));
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "command" (func $command (param i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{log_data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register")
    {subscriptions})
  (func (export "mod_call") (param i32 i32 i32) (result i64)
    (call $command (i32.const 1024) (i32.const {log_len}))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        log_data = data(&log),
        log_len = log.len(),
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the 1.3 wasm mod `id` with the manifest lines `lines` after `kind`.
fn wasm_package(dir: &Path, id: &str, lines: &str, code: &[u8]) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let text = format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n{lines}");
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, text.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// The owner `housing` answering `reply` (when given) and the listener, loaded deterministic and bound against the
/// game's system catalogue.
fn start(dir: &Path, reply: Option<Reply>) -> Mods {
    let mut enabled = vec!["listener"];
    wasm_package(dir, "listener", &format!("capabilities = {HOOK_CAPABILITIES}\n"), &listener_guest());
    if let Some(reply) = reply {
        let lines = "capabilities = [\"replace-economy-demand\"]\n\
                     [[providers]]\nname = \"housing\"\nreplaces = \"economy.demand@1\"\n";
        wasm_package(dir, "housing", lines, &owner_guest(reply));
        enabled.push("housing");
    }
    let mut mods = load(dir, Vec::new(), &enabled, Timing::Deterministic);
    mods.bind_base_catalogue();
    for id in &enabled {
        assert!(mods.is_running(id), "{id}: {:?} {:?}", mods.rows(), mods.problems());
    }
    mods
}

/// Runs `site_calls` with `mods` installed as this thread's session, and gives the runtime back.
fn installed<R>(mods: Mods, site_calls: impl FnOnce() -> R) -> (R, Mods) {
    site::install(Session { mods, world: Box::new(Bare) });
    let result = site_calls();
    let session = site::uninstall().expect("the session is installed");
    (result, session.mods)
}

fn calls(mods: &Mods, id: &str) -> u64 {
    mods.stats(id).expect("the mod is loaded").calls
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

/// Behaviour: the economy slot's site sends one frame to the owner's main instance and returns the decoded, checked
/// answer; a mod listening to every hook is never called, and the facts are built once.
/// Why: plan 6.1b and decision R1; a light slot is owner-only, not a subscriber walk, so a second mod can neither
/// see nor change the algorithm's answer.
#[test]
fn economy_slot_reaches_only_its_owner() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = start(dir.path(), Some(Reply::Values));
    assert!(mods.replaces(economy_demand_system()));
    let built = Cell::new(0);
    let (answer_given, mods) = installed(mods, || {
        economy_demand(|| {
            built.set(built.get() + 1);
            facts()
        })
    });
    assert_eq!(answer_given, SlotAnswer::Values(answer()));
    assert_eq!(built.get(), 1);
    assert_eq!(calls(&mods, "housing"), 1, "the owner is called once");
    assert_eq!(calls(&mods, "listener"), 0, "a listener of every hook is never called");
    assert!(mods.log_lines("listener").is_empty(), "{:?}", mods.log_lines("listener"));
    assert!(mods.is_running("housing"));
}

/// Behaviour: an owner that traps, or answers values that break the slot's rules, gives `Paused`: it is switched
/// off, still holds the slot, and the next update is `Paused` again without building facts (never the game's own
/// algorithm). An owner that delegates gives `Delegate` and keeps running.
/// Why: contract failure matrix; a faulted owner pauses the work at the last commit, the game's algorithm does not
/// silently resume, while an explicit delegation runs the game's algorithm once.
#[test]
fn a_trapping_owner_pauses_and_keeps_its_claim() {
    for reply in [Reply::Trap, Reply::Swapped] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mods = start(dir.path(), Some(reply));
        let built = Cell::new(0);
        let build = || {
            built.set(built.get() + 1);
            facts()
        };
        let ((first, second), mods) = installed(mods, || (economy_demand(build), economy_demand(build)));
        assert_eq!((first, second), (SlotAnswer::Paused, SlotAnswer::Paused));
        assert_eq!(built.get(), 1, "a switched-off owner is not asked again");
        assert!(mods.replaces(economy_demand_system()), "the faulted owner keeps its claim");
        assert!(
            matches!(status(&mods, "housing"), ModStatus::Loaded(RunState::Disabled(_))),
            "{:?}",
            status(&mods, "housing")
        );
        assert_eq!(calls(&mods, "listener"), 0);
    }

    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = start(dir.path(), Some(Reply::Delegate));
    let (delegated, mods) = installed(mods, || economy_demand(facts));
    assert_eq!(delegated, SlotAnswer::Delegate);
    assert!(mods.is_running("housing"));
    assert_eq!(calls(&mods, "housing"), 1);
}

/// Behaviour: with no session, and with a session whose mods do not own the slot, the site answers `Unclaimed`
/// without building the facts and without calling any mod.
/// Why: the vanilla fast path; an unowned slot must cost the game nothing and change nothing it computes.
#[test]
fn an_unclaimed_slot_never_builds_its_facts() {
    assert_eq!(economy_demand(|| unreachable!("no session builds no facts")), SlotAnswer::Unclaimed);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = start(dir.path(), None);
    assert!(!mods.replaces(economy_demand_system()));
    let (unclaimed, mods) = installed(mods, || economy_demand(|| unreachable!("an unowned slot builds no facts")));
    assert_eq!(unclaimed, SlotAnswer::Unclaimed);
    assert_eq!(calls(&mods, "listener"), 0);
}
