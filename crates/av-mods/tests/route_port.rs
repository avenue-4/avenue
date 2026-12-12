//! The route port over a booted provider mod (packet 5A, binding side): the package that holds `traffic.routes@1`
//! with its grant, its `[[providers]]` row and its `DECLARE_PROVIDER` gives a port the simulator's route seam drives;
//! the factory behind it is compiled once per owner load; the boot refuses a provider row the module never declared
//! and a route replacement next to a `TripGoalCost` subscriber; an owner that goes away pauses the port.

use av_mods::provider::{ModsRoutePort, ProviderCache, ProviderFault, ProviderLimits};
use av_mods::{Linked, ModId, ModStatus, Mods, Refused, Timing};
use avenue_mod_api::provider::schema::{
    BeginRecord, OpenRecord, PageKind, PageRecord, ResultKind, RouteRect, RouteRequest, RouteResult, SealRecord,
};
use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar, SimView, SystemId, TripGoalCostEvent};

use crate::support::{load, paths};

const SLOT: &str = "traffic.routes";

/// Builds `tests/fixtures/provider-guest` (the SDK provider: `export!(Router, provider = Routes)`) for wasm32 in the
/// debug profile into `target/provider-guest`; incremental after the first build.
fn compiled_guest() -> Vec<u8> {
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

/// A guest that registers the replacement `router` of `traffic.routes@1` and declares no provider.
fn undeclared_guest() -> Vec<u8> {
    let declaration = [
        avenue_mod_api::wire::to_bytes(&"router".to_owned()),
        avenue_mod_api::wire::to_bytes(&"traffic.routes@1".to_owned()),
    ]
    .concat();
    let data = declaration.iter().fold(String::new(), |mut text, byte| {
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("\\{byte:02x}"));
        text
    });
    let text = format!(
        r#"(module
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register") (call $declare (i32.const 3) (i32.const 1024) (i32.const {len})))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        len = declaration.len()
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the wasm mod `id` (API 1.3) that replaces the route slot with its grant and provider row.
fn router_package(dir: &std::path::Path, id: &str, code: &[u8]) {
    use std::io::Write as _;
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n\
         capabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"router\"\nreplaces = \"traffic.routes@1\"\n"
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

/// Listens to `TripGoalCost` (the synchronous goal-cost hook a search calls on the game thread).
#[derive(Default)]
struct GoalCost;

impl Hooks for GoalCost {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::TripGoalCost);
    }
    fn trip_goal_cost(&self, _view: &dyn SimView, _e: &TripGoalCostEvent) -> Option<f32> {
        Some(1.0)
    }
}

fn goal_cost() -> Linked {
    Linked {
        manifest: crate::support::native("goalcost", "[\"traffic\"]", ""),
        locales: &[],
        entry: || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(GoalCost) } },
    }
}

/// Loads what is in `dir` plus `linked` with `enabled` on, and binds the game's system catalogue as the boot does.
fn booted(dir: &std::path::Path, linked: Vec<Linked>, enabled: &[&str]) -> Mods {
    let mut mods = load(dir, linked, enabled, Timing::Deterministic);
    mods.bind_base_catalogue();
    mods
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

fn id(text: &str) -> ModId {
    ModId::new(text).expect("a valid id")
}

fn cache() -> ProviderCache {
    ProviderCache::new(Timing::Deterministic, ProviderLimits::default())
}

fn port(cache: &mut ProviderCache, mods: &Mods) -> ModsRoutePort {
    cache.route_port(mods, SLOT, 1).expect("the slot is held").expect("the holder is admitted")
}

fn open_record(system: u32, epoch: u32) -> OpenRecord {
    OpenRecord {
        system,
        slot_major: 1,
        schema: 1,
        cell_shift: 8,
        epoch,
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

/// A corridor of four type-0 cells of city generation `epoch` (0,0)..(0,3) in tile 0, each but the last leaving by +z, every cell costing 1000.
fn corridor(epoch: u32) -> (Vec<PageRecord>, u64) {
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
        PageRecord { kind: PageKind::Topology, page: 0, epoch, body: topology },
        PageRecord { kind: PageKind::Dynamic, page: 0, epoch, body: dynamic },
    ];
    (pages, digest)
}

/// Opens `port` for city generation `epoch` and publishes the corridor as the baseline of revision (17, 4).
fn open_and_publish(port: &mut ModsRoutePort, epoch: u32) -> Result<(), ProviderFault> {
    let ready = port.open(&open_record(port.system(), epoch))?;
    assert_eq!((ready.system, ready.columns), (port.system(), 0b1111));
    let (pages, digest) = corridor(epoch);
    let begin =
        BeginRecord { base_graph: 0, base_inputs: 0, target_graph: 17, target_inputs: 4, pages: 2, baseline: true };
    port.publish(&begin, &pages, &SealRecord { graph: 17, inputs: 4, digest })
}

/// Down the corridor (a path) and back up against its one-way direction (unreachable).
fn ask(port: &mut ModsRoutePort) -> Result<Vec<RouteResult>, ProviderFault> {
    // Each end is a row of three cells along x: the corridor cell is its only cell that is no corner.
    let request = |id, from: i16, to: i16| RouteRequest {
        id,
        leg: 0,
        start: RouteRect { x1: -1, z1: from, x2: 1, z2: from },
        goal: RouteRect { x1: -1, z1: to, x2: 1, z2: to },
        start_types: 1,
        allowed_types: 1,
        max_edges: 64,
        travellers: 1,
        purpose: 0,
    };
    let mut out = Vec::new();
    port.solve((17, 4), &[request(1, 0, 3), request(2, 3, 0)], &mut out)?;
    Ok(out)
}

fn assert_corridor_answers(out: &[RouteResult]) {
    assert_eq!(out.len(), 2);
    assert_eq!((out[0].kind, out[0].edges.as_slice()), (ResultKind::Path, [3, 43, 83].as_slice()));
    assert_eq!(out[1].kind, ResultKind::Unreachable);
}

/// Behaviour: the compiled SDK provider, booted as a mod that holds `traffic.routes@1` with its grant, provider row
/// and declaration, gives a route port for the slot's game system; the port opens, takes a baseline and answers a
/// solve with the legal path and `Unreachable` against the one-way corridor. A vanilla boot gives no port. Why: the
/// seam is bound only when the slot is claimed (contract section 3), and every byte crosses the real session.
#[test]
fn a_booted_provider_mod_answers_through_the_route_port() {
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &compiled_guest());
    let mods = booted(dir.path(), Vec::new(), &["router"]);
    assert_eq!(status(&mods, "router"), ModStatus::Loaded(av_mods::RunState::Running));
    let mut cache = cache();
    let mut port = port(&mut cache, &mods);
    assert!(mods.replaces(SystemId(port.system())), "the port drives the claimed game system");
    open_and_publish(&mut port, 1).expect("the guest seals the host's digest");
    assert_corridor_answers(&ask(&mut port).expect("answered"));

    let vanilla = tempfile::tempdir().expect("a temp folder");
    let mods = booted(vanilla.path(), Vec::new(), &[]);
    assert!(cache.route_port(&mods, SLOT, 1).is_none(), "nothing holds the slot");
}

/// Behaviour: the factory is compiled once for the owner's load and reused by every port asked for it, across
/// passes and a city reopen (a closed port opened again for another city generation); one port keeps one instance
/// across many solves. Why: compiling per pass or per city would stall the game thread and drop the instance's
/// state (contract section 4; W24 remaining item 4).
#[test]
fn the_factory_is_made_once_across_passes_and_city_reopen() {
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &compiled_guest());
    let mods = booted(dir.path(), Vec::new(), &["router"]);
    let mut cache = cache();
    let mut first = port(&mut cache, &mods);
    open_and_publish(&mut first, 1).expect("published");
    for _pass in 0..3 {
        assert_corridor_answers(&ask(&mut first).expect("answered"));
    }
    assert_eq!(first.session_stats().map(|stats| stats.instantiations), Some(1));
    first.close();
    open_and_publish(&mut first, 2).expect("the closed port opens for the next city");
    assert_corridor_answers(&ask(&mut first).expect("answered"));

    let mut reopened = port(&mut cache, &mods);
    open_and_publish(&mut reopened, 3).expect("a port for a reopened city");
    assert_corridor_answers(&ask(&mut reopened).expect("answered"));
    assert_eq!(cache.factories_made(), 1, "one compile for the owner's load");
}

/// Behaviour: a wasm module whose manifest has `[[providers]]` for the route slot, and which registers the
/// replacement but never sends `DECLARE_PROVIDER`, is refused at boot with a named reason; the slot stays the
/// game's and gives no port. Why: a provider row without the module's declaration must not run (W19 remaining 1).
#[test]
fn a_provider_without_its_declaration_is_refused_at_boot() {
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &undeclared_guest());
    let mods = load(dir.path(), Vec::new(), &["router"], Timing::Deterministic);
    let refused = Refused::ProviderMismatch { name: "router".to_owned(), replaces: "traffic.routes@1".to_owned() };
    assert_eq!(status(&mods, "router"), ModStatus::Refused(refused));
    let mut mods = mods;
    mods.bind_base_catalogue();
    assert!(cache().route_port(&mods, SLOT, 1).is_none(), "a refused module holds nothing");
}

/// Behaviour: a mod listening to `TripGoalCost` next to a mod replacing `traffic.routes@1` refuses the replacement,
/// naming both and suggesting the cost transform, and the subscriber keeps running; the same pair formed live (the
/// subscriber enabled while the provider holds the slot) refuses the subscriber, naming both. Why: contract section
/// 5: the synchronous hook would need a guest call back onto the game thread from the route provider's search.
#[test]
fn a_goal_cost_subscriber_and_a_route_provider_are_refused_together() {
    let wasm = compiled_guest();
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &wasm);
    let mods = booted(dir.path(), vec![goal_cost()], &["router", "goalcost"]);
    let refused = Refused::TripGoalCostWithRouteProvider { subscriber: id("goalcost"), provider: id("router") };
    let text = refused.to_string();
    assert!(text.contains("goalcost") && text.contains("router") && text.contains("cost transform"), "{text}");
    assert_eq!(status(&mods, "router"), ModStatus::Refused(refused));
    assert!(mods.is_running("goalcost"), "the legacy hook alone keeps working");
    assert!(cache().route_port(&mods, SLOT, 1).is_none(), "the game keeps its own routes");

    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &wasm);
    let mut mods = booted(dir.path(), vec![goal_cost()], &["router"]);
    assert!(mods.is_running("router"));
    let error = mods.enable_live("goalcost").expect_err("the slot is replaced");
    let text = error.to_string();
    assert!(text.contains("goalcost") && text.contains("router") && text.contains("cost transform"), "{text}");
    assert!(!mods.is_running("goalcost"));
    assert!(mods.is_running("router"));
}

/// Behaviour: once the owner is disabled (or reloaded) the cache retires its gate: the bound port refuses every
/// operation with `StaleOwner` instead of answering, and the port asked at the next city open is the same paused
/// one, never none. Why: integrator decision "a disabled/failed replacement owner keeps its claim and pauses
/// required work (no silent vanilla)".
#[test]
fn an_owner_going_away_pauses_the_port() {
    let dir = tempfile::tempdir().expect("a temp folder");
    router_package(dir.path(), "router", &compiled_guest());
    let mut mods = booted(dir.path(), Vec::new(), &["router"]);
    let mut cache = cache();
    let mut bound = port(&mut cache, &mods);
    open_and_publish(&mut bound, 1).expect("published");
    assert_eq!(cache.sync(&mods), 0, "nothing changed");
    assert_corridor_answers(&ask(&mut bound).expect("answered"));

    mods.disable_live("router").expect("the player turns the owner off");
    assert_eq!(cache.sync(&mods), 1, "the owner's port is retired");
    assert_eq!(ask(&mut bound).err(), Some(ProviderFault::StaleOwner));
    assert_eq!(bound.session_stats(), None, "the instance is dropped");
    assert_eq!(open_and_publish(&mut bound, 2).err(), Some(ProviderFault::StaleOwner));

    let mut next_city = cache.route_port(&mods, SLOT, 1).expect("the slot stays paused").expect("a port");
    assert_eq!(open_and_publish(&mut next_city, 3).err(), Some(ProviderFault::StaleOwner));
    assert_eq!(cache.factories_made(), 1);
}
