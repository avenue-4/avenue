//! System binding (API 1.3): an added system steps once per step, a replacement is never stepped, a claim is refused
//! for a repeat inside one registration, a missing grant, a manifest/module mismatch, a competing claim, a derived id
//! collision or an unknown slot; a refused system command comes back as a typed receipt.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{BaseSystem, Linked, ModId, ModStatus, Mods, Refused, Timing, added_system_id};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    API, AgentAnswer, Command, CommandReceiptEvent, Date, Hook, Hooks, LogCommand, NativeMod, ReceiptReason, Registrar,
    SimHost, SystemAgentEvent, SystemId, SystemSpec, SystemStepEvent, TickEvent,
};
use zip::write::SimpleFileOptions;

use crate::support::{Recorder, load, paths};

/// The route slot of the game's catalogue, under a test id.
const ROUTES: BaseSystem<'static> = BaseSystem { id: SystemId(100), name: "traffic.routes@1" };
/// The grant a replacement of the route slot needs.
const GRANT: &str = "replace-traffic-routes";

/// The manifest of the native mod `id` at API 1.3, with `capabilities` and `extra` (providers, load order) before
/// `[native]`. Leaked, as `Linked` holds a `&'static str`.
fn manifest(id: &str, capabilities: &[&str], extra: &str) -> &'static str {
    let listed = capabilities.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
         capabilities = [{listed}]\n{extra}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

/// The `[[providers]]` row of a system `name` replacing `slot`.
fn provider(name: &str, slot: &str) -> String {
    format!("[[providers]]\nname = \"{name}\"\nreplaces = \"{slot}\"\n")
}

fn link(manifest: &'static str, entry: fn() -> NativeMod) -> Linked {
    Linked { locales: &[], manifest, entry }
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

fn tick(mods: &mut Mods) {
    mods.tick(&Recorder::default(), &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut Vec::new());
}

fn id(text: &str) -> ModId {
    ModId::new(text).expect("a valid id")
}

/// Declares the systems `SYSTEMS` names (`(name, replaces)`), listens to `SystemStep`, `SystemAgent` and
/// `CommandReceipt`, logs every step and receipt, and answers every agent.
struct Declares<const N: usize>;

trait Systems {
    const SYSTEMS: &'static [(&'static str, Option<&'static str>)];
}

macro_rules! declares {
    ($n:literal => $($name:literal $(replaces $target:literal)?),*) => {
        impl Systems for Declares<$n> {
            const SYSTEMS: &'static [(&'static str, Option<&'static str>)] =
                &[$(($name, declares!(@target $($target)?))),*];
        }
    };
    (@target) => { None };
    (@target $target:literal) => { Some($target) };
}

declares!(0 => "counter");
declares!(1 => "router" replaces "traffic.routes@1");
declares!(2 => "counter", "counter");
declares!(3 => "router" replaces "traffic.routes@1", "spare" replaces "traffic.routes@1");
declares!(4 => "router" replaces "traffic.routes@2");
declares!(5 => "extra");

impl<const N: usize> Hooks for Declares<N>
where
    Declares<N>: Systems,
{
    fn register(&self, r: &mut dyn Registrar) {
        for &(name, replaces) in Self::SYSTEMS {
            r.system(SystemSpec { name, replaces });
        }
        r.subscribe(Hook::SystemStep);
        r.subscribe(Hook::SystemAgent);
        r.subscribe(Hook::CommandReceipt);
    }
    fn system_step(&self, host: &mut dyn SimHost, e: &mut SystemStepEvent) {
        host.log(&format!("step {}", e.system.0));
    }
    fn system_agent(&self, _host: &mut dyn SimHost, _e: &SystemAgentEvent) -> Option<AgentAnswer> {
        Some(AgentAnswer::Done)
    }
}

fn entry<const N: usize>() -> NativeMod
where
    Declares<N>: Systems,
{
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Declares::<N>) } }
}

/// Loads the linked mods, all enabled and trusted, and binds them against `base`.
fn bound(dir: &Path, linked: Vec<Linked>, base: &[BaseSystem<'_>]) -> Mods {
    let ids: Vec<String> = linked.iter().map(|l| l.manifest.split('"').nth(1).expect("an id").to_owned()).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut mods = load(dir, linked, &ids, Timing::Deterministic);
    mods.bind_systems(base);
    mods
}

/// Behaviour: an added system is stepped exactly once per step; a replacement its owner also listens to
/// `SystemStep` for is never stepped, though the owner holds the slot. Why: contract section 3 item 6; a replacement
/// runs at the game's own boundary, and scheduling it again through `SystemStep` would run it twice.
#[test]
fn an_added_system_steps_once_and_a_replacement_is_never_stepped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let router = manifest("router", &[GRANT], &provider("router", "traffic.routes@1"));
    let linked = vec![link(manifest("adder", &[], ""), entry::<0>), link(router, entry::<1>)];
    let mut mods = bound(dir.path(), linked, &[ROUTES]);
    assert!(mods.is_running("adder") && mods.is_running("router"), "{:?}", mods.rows());
    assert!(mods.replaces(ROUTES.id));
    tick(&mut mods);
    let counter = added_system_id(&id("adder"), "counter");
    assert_eq!(mods.log_lines("adder"), [format!("step {}", counter.0)]);
    assert!(mods.log_lines("router").is_empty(), "{:?}", mods.log_lines("router"));
    tick(&mut mods);
    assert_eq!(mods.log_lines("adder").len(), 2, "once more on the next step, not more");
}

/// Behaviour: a registration that names one system twice, or claims one slot twice, is refused whole with
/// `DuplicateSystem`, before it is compared with any other mod. Why: contract section 3 "Evolution"; a repeat would
/// be stepped twice or hold the slot under two names.
#[test]
fn a_system_declared_twice_by_one_mod_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let twice = manifest(
        "twice",
        &[GRANT],
        &format!("{}{}", provider("router", "traffic.routes@1"), provider("spare", "traffic.routes@1")),
    );
    let linked = vec![link(manifest("repeat", &[], ""), entry::<2>), link(twice, entry::<3>)];
    let mut mods = load(dir.path(), linked, &["repeat"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    assert_eq!(status(&mods, "repeat"), ModStatus::Refused(Refused::DuplicateSystem { name: "counter".to_owned() }));
    tick(&mut mods);
    assert!(mods.log_lines("repeat").is_empty(), "a refused mod is never stepped");

    // Two claims of one slot: the manifest cannot even say so (one provider per slot), so the module alone is checked.
    let dir = tempfile::tempdir().expect("a temp folder");
    let single = manifest("twice", &[GRANT], &provider("router", "traffic.routes@1"));
    let mods = bound(dir.path(), vec![link(single, entry::<3>)], &[ROUTES]);
    assert_eq!(
        status(&mods, "twice"),
        ModStatus::Refused(Refused::DuplicateSystem { name: "traffic.routes@1".to_owned() })
    );
    assert!(!mods.replaces(ROUTES.id));
}

/// Behaviour: two mods claiming one slot at cold start are both refused, each naming the other, and nothing owns the
/// slot, whatever order they were discovered in. Why: contract section 3 item 5 and failure matrix row 2; swapping
/// discovery order must give the same owner (none: the game's own) and the same diagnostic, never a priority-based
/// silent winner.
#[test]
fn competing_claims_give_the_same_owner_and_diagnostic_in_either_discovery_order() {
    let alpha = manifest("alpha", &[GRANT], &provider("router", "traffic.routes@1"));
    let beta = manifest("beta", &[GRANT], &provider("router", "traffic.routes@1"));
    let mut outcomes = Vec::new();
    for reversed in [false, true] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut list = vec![link(alpha, entry::<1>), link(beta, entry::<1>)];
        if reversed {
            list.reverse();
        }
        let mods = bound(dir.path(), list, &[ROUTES]);
        outcomes.push((mods.replaces(ROUTES.id), status(&mods, "alpha"), status(&mods, "beta")));
    }
    let contested = |with: &str| {
        ModStatus::Refused(Refused::SystemContested { name: "traffic.routes@1".to_owned(), with: vec![id(with)] })
    };
    let expected = (false, contested("beta"), contested("alpha"));
    assert_eq!(outcomes, [expected.clone(), expected]);
}

/// Behaviour: an added system whose derived id equals a game system's id is refused with `SystemIdCollision`, naming
/// the game system; the game system keeps its id. Why: contract section 3 item 6; a numeric id is a session
/// optimisation of the owner/name pair, so two names must never share one.
#[test]
fn an_added_id_that_collides_is_refused_and_the_first_keeps_it() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let colliding = BaseSystem { id: added_system_id(&id("adder"), "extra"), name: "traffic.routes@1" };
    let mods = bound(dir.path(), vec![link(manifest("adder", &[], ""), entry::<5>)], &[colliding]);
    assert_eq!(
        status(&mods, "adder"),
        ModStatus::Refused(Refused::SystemIdCollision {
            name: "extra".to_owned(),
            id: colliding.id.0,
            with: "the game system traffic.routes@1".to_owned(),
        })
    );
}

/// Behaviour: a claim of a slot the game does not have, here a newer major of the route slot, is refused with
/// `UnknownSystem` and holds nothing. Why: contract failure matrix row 1 ("claim a newer major").
#[test]
fn a_claim_of_an_unknown_slot_or_major_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let newer = manifest("newer", &[GRANT], &provider("router", "traffic.routes@2"));
    let mods = bound(dir.path(), vec![link(newer, entry::<4>)], &[ROUTES]);
    assert_eq!(
        status(&mods, "newer"),
        ModStatus::Refused(Refused::UnknownSystem { name: "traffic.routes@2".to_owned() })
    );
    assert!(!mods.replaces(ROUTES.id) && !mods.replaces(SystemId(101)));
}

/// Behaviour: a registered replacement without its grant is refused with `MissingSystemGrant`; one with its grant
/// but no matching `[[providers]]` row, or a manifest row the module does not register, is refused with
/// `ProviderMismatch`. Nothing holds the slot after any of them. Why: contract section 3 item 3; the loader checks
/// the manifest contract against the registration of that exact module and the grant, before activation.
#[test]
fn a_replacement_without_grant_or_matching_provider_is_refused() {
    let cases: [(&'static str, fn() -> NativeMod, Refused); 3] = [
        (
            manifest("router", &["traffic"], ""),
            entry::<1>,
            Refused::MissingSystemGrant { name: "traffic.routes@1".to_owned(), needed: GRANT.to_owned() },
        ),
        (
            manifest("router", &[GRANT], ""),
            entry::<1>,
            Refused::ProviderMismatch { name: "router".to_owned(), replaces: "traffic.routes@1".to_owned() },
        ),
        (
            manifest("router", &[GRANT], &provider("metro", "traffic.routes@1")),
            entry::<0>,
            Refused::ProviderMismatch { name: "metro".to_owned(), replaces: "traffic.routes@1".to_owned() },
        ),
    ];
    for (text, make, refused) in cases {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mods = bound(dir.path(), vec![link(text, make)], &[ROUTES]);
        assert_eq!(status(&mods, "router"), ModStatus::Refused(refused.clone()), "{refused}");
        assert!(!mods.replaces(ROUTES.id), "{refused}");
    }
}

/// Panics when an agent of its replacement is asked: the runtime switches it off for the fault.
#[derive(Default)]
struct Faulty;

impl Hooks for Faulty {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
        r.subscribe(Hook::SystemAgent);
    }
    fn system_agent(&self, _host: &mut dyn SimHost, _e: &SystemAgentEvent) -> Option<AgentAnswer> {
        panic!("a broken router");
    }
}

/// Behaviour: a replacement owner switched off for a fault keeps its claim: the slot still reads as replaced (the
/// game does not silently resume its own algorithm), the owner is not asked again, and a later claimant enabled live
/// is refused naming the paused owner. Once the owner is unloaded, its stale key holds nothing. Why: integrator
/// decision for 3A/5A and the contract failure matrix (pause at the last commit, no automatic switch).
#[test]
fn a_failed_owner_keeps_its_claim_and_pauses_and_a_stale_key_holds_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let first = manifest("first", &[GRANT], &provider("router", "traffic.routes@1"));
    let second = manifest("second", &[GRANT], &provider("router", "traffic.routes@1"));
    let list = vec![
        link(first, || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Faulty) } }),
        link(second, entry::<1>),
    ];
    let mut mods = load(dir.path(), list, &["first"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    let world = Recorder::default();
    let event = SystemAgentEvent { system: ROUTES.id, agent: 1 };
    assert_eq!(mods.system_agent(&world, &event, &mut Vec::new()), None, "the faulty owner answers nothing");
    assert!(!mods.is_running("first"), "switched off for the fault");
    assert!(mods.replaces(ROUTES.id), "the paused owner keeps the slot");
    assert_eq!(mods.system_agent(&world, &event, &mut Vec::new()), None);
    let refused = mods.enable_live("second").expect_err("the slot is held by the paused owner");
    assert!(refused.to_string().contains("already replaced by first"), "{refused}");

    mods.disable_live("first").expect("the player turns the owner off");
    assert!(!mods.replaces(ROUTES.id), "an unloaded owner's stale key holds nothing");
    mods.enable_live("second").expect("the released slot can be claimed");
    assert!(mods.replaces(ROUTES.id));
    assert_eq!(mods.system_agent(&world, &event, &mut Vec::new()), Some(AgentAnswer::Done));
}

/// Adds the system `counter`, listens to `Tick` and `CommandReceipt`; on every tick sends a command to its own
/// system and one to a system it does not own; logs every receipt.
#[derive(Default)]
struct Sender;

const FOREIGN: SystemId = SystemId(12_345);

impl Hooks for Sender {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "counter", replaces: None });
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::CommandReceipt);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        let own = added_system_id(&ModId::new("sender").expect("a valid id"), "counter");
        host.command(Command::System { system: own, command: 3, arguments: vec![1] });
        host.command(Command::System { system: FOREIGN, command: 4, arguments: vec![] });
    }
    fn command_receipt(&self, host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
        host.log(&format!("receipt {} {} {:?} {:?}", e.system.0, e.command, e.status(), e.reason()));
    }
}

/// Behaviour: a system command nothing handles is not dropped silently: the sender gets a `CommandReceipt` after the
/// step, `NoHandler` for its own system and `NotOwned` for another, in the order sent, once each, and nothing reaches
/// the game. Why: contract failure matrix row 1 (an unsupported command returns a typed refusal with the operation).
#[test]
fn an_unhandled_system_command_comes_back_as_a_receipt() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let list = vec![link(manifest("sender", &[], ""), || NativeMod {
        api: API,
        create: || -> Box<dyn Hooks> { Box::new(Sender) },
    })];
    let mut mods = bound(dir.path(), list, &[ROUTES]);
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.tick(&world, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    assert!(out.is_empty(), "no system command reaches the game: {out:?}");
    let own = added_system_id(&id("sender"), "counter");
    let receipts: Vec<&str> = mods.log_lines("sender").into_iter().filter(|line| line.starts_with("receipt")).collect();
    assert_eq!(
        receipts,
        [
            format!("receipt {} 3 Some(Refused) Some(NoHandler)", own.0),
            format!("receipt {} 4 Some(Refused) Some(NotOwned)", FOREIGN.0),
        ]
    );
    assert_eq!(CommandReceiptEvent::refused(own, 3, ReceiptReason::NoHandler).reason(), Some(ReceiptReason::NoHandler));
}

/// Escapes bytes for a WebAssembly text data segment.
fn data(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    })
}

/// A compiled guest declaring the API line `api` (packed) and one system `name` replacing `replaces` (empty: adds
/// it), subscribed to `SystemStep`, that sends `Log::Info("step")` on every step.
fn system_guest(api: u32, name: &str, replaces: &str) -> Vec<u8> {
    let declaration = [to_bytes(&name.to_owned()), to_bytes(&replaces.to_owned())].concat();
    let log = to_bytes(&Command::Log(LogCommand::Info("step".to_owned())));
    let step = Hook::SystemStep.wire_id();
    // A replacement also declares its provider (declaration kind 6), as the loader requires of a `[[providers]]` row.
    let provider = replaces.split_once('@').map_or_else(Vec::new, |(slot, major)| {
        to_bytes(&avenue_mod_api::provider::schema::ProviderDecl {
            slot: slot.to_owned(),
            major: major.parse().expect("a numeric major"),
            contract: avenue_mod_api::provider::schema::PROVIDER_CONTRACT,
            workspace_bytes: 4 << 20,
            columns: avenue_mod_api::provider::schema::COLUMNS_V1,
        })
    });
    let declare_provider = if provider.is_empty() {
        String::new()
    } else {
        format!("(call $declare (i32.const 6) (i32.const 3072) (i32.const {}))", provider.len())
    };
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (import "host" "command" (func $command (param i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{declaration_data}")
  (data (i32.const 2048) "{log_data}")
  (data (i32.const 3072) "{provider_data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const {api}))
  (func (export "mod_register")
    (call $declare (i32.const 3) (i32.const 1024) (i32.const {declaration_len}))
    {declare_provider}
    (call $subscribe (i32.const {step})))
  (func (export "mod_call") (param $hook i32) (param i32 i32) (result i64)
    (if (i32.eq (local.get $hook) (i32.const {step})) (then (call $command (i32.const 2048) (i32.const {log_len}))))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        declaration_data = data(&declaration),
        declaration_len = declaration.len(),
        log_data = data(&log),
        log_len = log.len(),
        provider_data = data(&provider),
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the wasm mod `id` with the manifest lines `lines` after `kind`.
fn wasm_package(dir: &Path, id: &str, api: &str, lines: &str, code: &[u8]) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let text =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"{api}\"\nkind = \"wasm\"\n{lines}");
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, text.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// Behaviour: a compiled guest built for API 1.2 that adds a system has it stepped exactly once per step; a
/// compiled 1.3 guest that replaces the route slot with its grant, provider row and provider declaration holds the
/// slot and is never stepped. Why: plan 3A evidence ("a compiled guest adds a system that executes once"); an older guest keeps
/// working unchanged under 1.3.
#[test]
fn compiled_guests_add_a_system_that_steps_once_and_a_replacement_that_does_not() {
    let dir = tempfile::tempdir().expect("a temp folder");
    wasm_package(dir.path(), "adder", "1.2", "capabilities = []\n", &system_guest(0x1_0002, "counter", ""));
    let lines = format!("capabilities = [\"{GRANT}\"]\n{}", provider("router", "traffic.routes@1"));
    wasm_package(dir.path(), "router", "1.3", &lines, &system_guest(0x1_0003, "router", "traffic.routes@1"));
    let mut mods = load(dir.path(), Vec::new(), &["adder", "router"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    assert!(mods.is_running("adder") && mods.is_running("router"), "{:?} {:?}", mods.rows(), mods.problems());
    assert!(mods.replaces(ROUTES.id));
    tick(&mut mods);
    assert_eq!(mods.log_lines("adder"), ["step"]);
    assert!(mods.log_lines("router").is_empty(), "{:?}", mods.log_lines("router"));
    assert_eq!(mods.stats("router").expect("loaded").calls, 0, "the replacement guest is never called to step");
    tick(&mut mods);
    assert_eq!(mods.log_lines("adder"), ["step", "step"]);
}
