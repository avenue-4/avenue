//! The two route hooks of API 1.3 through the runtime: `RouteCostTransform` (77), the ordered cost adjustments asked
//! on the game thread before a route provider's inputs are published, and `RouteCommitted` (76), the read-only notice
//! of a committed route. Each needs its own capability, a malformed adjustment list is refused with a diagnostic, and
//! with no listener the site never builds its event.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModPaths, Mods, Timing, WorldView, run_inline,
};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    API, CellXZ, CostDelta, Date, Hook, Hooks, MAX_COST_DELTAS, Money, NativeMod, ObjRef, Registrar,
    RouteCommittedEvent, RouteCostTransformEvent, SimHost, SimView, SystemId, ZoneType,
};

/// A manifest of a native mod of API 1.3 with the capabilities `caps`, loaded after `after` when it is not empty, and
/// `runtime` appended (a `[runtime]` table, or nothing).
fn manifest(id: &str, caps: &str, after: &str, runtime: &str) -> &'static str {
    let load = if after.is_empty() { String::new() } else { format!("[load]\nafter = [\"{after}\"]\n") };
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\ncapabilities = \
         [{caps}]\n{load}{runtime}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// The answer of pricer `KIND`.
fn pricing(kind: u8) -> Vec<CostDelta> {
    let delta = |edge, delta_ms| CostDelta { edge, delta_ms };
    match kind {
        // +5 minutes on edge 400.
        0 => vec![delta(400, 300_000)],
        // A discount on edge 400 and a toll on edge 800.
        1 => vec![delta(400, -60_000), delta(800, 1_000)],
        // Unsorted.
        2 => vec![delta(800, 1), delta(400, 1)],
        // Edge 400 twice.
        3 => vec![delta(400, 1), delta(400, 2)],
        // One over the cap.
        _ => (0..=MAX_COST_DELTAS as u32).map(|edge| delta(edge, 1)).collect(),
    }
}

/// The calls the pricers saw, as `"<kind> <city> <graph> <inputs>"`.
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Subscribes to the cost transform and answers [`pricing`]`(KIND)`.
struct Pricer<const KIND: u8>;

impl<const KIND: u8> Hooks for Pricer<KIND> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RouteCostTransform);
    }
    fn route_cost_transform(&self, _view: &dyn SimView, e: &RouteCostTransformEvent) -> Vec<CostDelta> {
        ASKED.lock().expect("unpoisoned").push(format!("{KIND} {} {} {}", e.city, e.graph, e.inputs));
        pricing(KIND)
    }
}

fn pricer<const KIND: u8>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Pricer::<KIND>) } }
}

/// The notices the observer saw, as `"<request> <sequence> <edges> <cost> <transfers>"`.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Subscribes to the committed routes and records each.
struct Dashboard;

impl Hooks for Dashboard {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RouteCommitted);
    }
    fn route_committed(&self, _host: &mut dyn SimHost, e: &mut RouteCommittedEvent) {
        let line = format!("{} {} {} {} {}", e.request, e.sequence, e.edges, e.cost_ms, e.transfers);
        SEEN.lock().expect("unpoisoned").push(line);
    }
}

fn dashboard() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Dashboard) } }
}

fn paths(dir: &Path) -> ModPaths {
    ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") }
}

fn start(dir: &Path, linked: Vec<Linked>, ids: &[&str], timing: Timing) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for id in ids {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

fn id(id: &str) -> ModId {
    ModId::new(id).expect("a valid id")
}

const TRANSFORM: &str = "\"transform-traffic-costs\"";
const EVENT: RouteCostTransformEvent = RouteCostTransformEvent { city: 9, graph: 17, inputs: 5 };

/// The declaration problems of mod `of`.
fn declarations(mods: &Mods, of: &str) -> Vec<String> {
    mods.problems()
        .iter()
        .filter_map(|problem| match problem {
            ModError::Declaration { id, message } if id.as_str() == of => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Behaviour: every pricer is asked once with the event, and each answer comes back with its mod's id, in load order
/// (not the list order), unmerged.
/// Why: contract section 5 composes the transforms in resolved order with a checked accumulator; the host composes
/// against the published costs, so it needs each list whole and the order of the mods.
#[test]
fn the_cost_transforms_come_back_apart_in_load_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("toll", TRANSFORM, "base", ""), entry: pricer::<1> },
        Linked { locales: &[], manifest: manifest("base", TRANSFORM, "", ""), entry: pricer::<0> },
    ];
    let mut mods = start(dir.path(), linked, &["toll", "base"], Timing::Deterministic);
    ASKED.lock().expect("unpoisoned").clear();
    assert!(mods.wants(Hook::RouteCostTransform));
    let answers = mods.route_cost_transform(&World, &EVENT, &mut Vec::new());
    assert_eq!(answers, [(id("base"), pricing(0)), (id("toll"), pricing(1))]);
    assert_eq!(*ASKED.lock().expect("unpoisoned"), ["0 9 17 5", "1 9 17 5"]);
}

/// Behaviour: an unsorted list, a list naming one edge twice and a list over [`MAX_COST_DELTAS`] are each refused
/// whole, with a line in the mod's log naming why; the well-formed answer of another mod still comes back.
/// Why: the host composes per edge in one pass over sorted lists; a malformed list must not half-apply.
#[test]
fn malformed_cost_lists_are_refused_whole_with_a_diagnostic() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("good", TRANSFORM, "", ""), entry: pricer::<0> },
        Linked { locales: &[], manifest: manifest("unsorted", TRANSFORM, "good", ""), entry: pricer::<2> },
        Linked { locales: &[], manifest: manifest("twice", TRANSFORM, "unsorted", ""), entry: pricer::<3> },
        Linked { locales: &[], manifest: manifest("huge", TRANSFORM, "twice", ""), entry: pricer::<4> },
    ];
    let mut mods = start(dir.path(), linked, &["good", "unsorted", "twice", "huge"], Timing::Deterministic);
    let answers = mods.route_cost_transform(&World, &EVENT, &mut Vec::new());
    assert_eq!(answers, [(id("good"), pricing(0))]);
    let log = |of: &str| mods.log_lines(of).join("\n");
    assert!(log("unsorted").contains("not sorted"), "{}", log("unsorted"));
    assert!(log("twice").contains("edge 400 twice"), "{}", log("twice"));
    assert!(log("huge").contains("4097 adjustments are over the cap of 4096"), "{}", log("huge"));
    assert!(log("good").is_empty(), "{}", log("good"));
}

/// Behaviour: a subscription to the cost transform needs `transform-traffic-costs` (`traffic` alone is not enough),
/// and one to the committed routes needs `traffic`; without it the subscription is dropped at load with a declaration
/// problem and the hook has no listener.
/// Why: pricing changes simulation outcomes, so it does not ride on passive traffic observation (SCHEMA wave 5).
#[test]
fn the_route_hooks_need_their_capabilities() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("observer", "\"traffic\"", "", ""), entry: pricer::<0> },
        Linked { locales: &[], manifest: manifest("blind", TRANSFORM, "", ""), entry: dashboard },
    ];
    let mut mods = start(dir.path(), linked, &["observer", "blind"], Timing::Deterministic);
    assert!(!mods.wants(Hook::RouteCostTransform));
    assert!(!mods.wants(Hook::RouteCommitted));
    assert_eq!(
        declarations(&mods, "observer"),
        ["the hook route_cost_transform needs the capability \"transform-traffic-costs\""]
    );
    assert_eq!(declarations(&mods, "blind"), ["the hook route_committed needs the capability \"traffic\""]);
    assert!(mods.route_cost_transform(&World, &EVENT, &mut Vec::new()).is_empty());
}

/// Behaviour: a pricer that asks to be left out of deterministic runs (`deterministic = "skip"`) has its cost
/// transform subscription dropped at load in play, with a declaration problem.
/// Why: pricing changes routes, so a replay without the pricer would diverge from the play it records; the transform
/// requires `deterministic = "run"`.
#[test]
fn a_cost_transform_must_run_in_deterministic_runs() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let skip = "[runtime]\ndeterministic = \"skip\"\n";
    let linked = vec![Linked { locales: &[], manifest: manifest("cosmetic", TRANSFORM, "", skip), entry: pricer::<0> }];
    let mut mods = start(dir.path(), linked, &["cosmetic"], Timing::Play);
    assert!(mods.is_running("cosmetic"));
    assert!(!mods.wants(Hook::RouteCostTransform));
    assert_eq!(
        declarations(&mods, "cosmetic"),
        ["the hook route_cost_transform changes routes, so it needs [runtime] deterministic = \"run\""]
    );
    assert!(mods.route_cost_transform(&World, &EVENT, &mut Vec::new()).is_empty());
}

/// Behaviour: a committed-route notice reaches the observer with every field as sent.
/// Why: the dashboard reads the committed result per request (contract section 5, result topic).
#[test]
fn a_committed_route_reaches_its_observer() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: manifest("dash", "\"traffic\"", "", ""), entry: dashboard }];
    let mut mods = start(dir.path(), linked, &["dash"], Timing::Deterministic);
    SEEN.lock().expect("unpoisoned").clear();
    assert!(mods.wants(Hook::RouteCommitted));
    let mut event = RouteCommittedEvent {
        city: 9,
        sequence: 3,
        request: 7,
        system: SystemId(5),
        edges: 41,
        cost_ms: 600_000,
        transfers: 2,
    };
    mods.notify_route_committed(&World, &mut event, &mut Vec::new());
    assert_eq!(*SEEN.lock().expect("unpoisoned"), ["7 3 41 600000 2"]);
}

/// Behaviour: with no session the sites answer nothing and never build their events.
/// Why: a vanilla game must pay no event construction for the route hooks (determinism and cost rules).
#[test]
fn no_listener_builds_no_route_event() {
    let _ = av_mods::site::uninstall();
    let answers = av_mods::site::route_cost_transform(|| panic!("the event was built with no listener"));
    assert!(answers.is_empty());
    av_mods::site::route_committed(|| panic!("the notice was built with no listener"));
}

/// A wasm guest of API 1.3 that subscribes to the cost transform and answers every call with `answer`.
fn transform_guest(answer: &[u8]) -> Vec<u8> {
    let bytes = answer.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    });
    let packed = (1024_u64 << 32) | u64::try_from(answer.len()).expect("small");
    let hook = Hook::RouteCostTransform.wire_id();
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{bytes}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register") (call $subscribe (i32.const {hook})))
  (func (export "mod_call") (param $hook i32) (param i32 i32) (result i64)
    (if (i32.eq (local.get $hook) (i32.const {hook})) (then (return (i64.const {packed}))))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#
    );
    wat::parse_str(text).expect("valid text")
}

/// Behaviour: a wasm guest's answer bytes decode as its adjustment list.
/// Why: the codec is the wire contract a guest SDK writes; the native path alone would not prove it.
#[test]
fn a_wasm_pricer_answers_through_the_wire() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods_dir = paths(dir.path()).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"wasm-pricer\"\nname = \"wasm-pricer\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n\
         capabilities = [{TRANSFORM}]\n"
    );
    let code = transform_guest(&to_bytes(&pricing(1)));
    let file = std::fs::File::create(mods_dir.join(format!("wasm-pricer.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut mods = start(dir.path(), Vec::new(), &["wasm-pricer"], Timing::Deterministic);
    assert!(mods.is_running("wasm-pricer"), "{:?}", mods.problems());
    let answers = mods.route_cost_transform(&World, &EVENT, &mut Vec::new());
    assert_eq!(answers, [(id("wasm-pricer"), pricing(1))]);
}
