//! The independent proof of `traffic.routes@1` at city level (docs/WASM-MODDING-PLAN.md, "Replacing route selection"
//! -> "Independent proof"): compiled wasm guests booted by the game's own mod boot as installed packages, the route
//! port offered at city open by the game, and the real traffic simulator running its trip pass over the proof city
//! (`av_sim::traffic_simulator::test_support`).
//!
//! The city has one freight trip and two legal routes to its lot: A, truck -> freight rail -> truck through two
//! switches (600,000 milli-cost, two transfers), and B, truck by road (840,000, no transfer). What a run committed is
//! read from the city, never from a guest: the traffic the pass put on the rail and on B's road, the trip's state and
//! the host-measured notice the dashboard package received.
//!
//! The commute city (`ProofTrip::Commute`) holds one round trip over the same routes by car and passenger train
//! instead: each leg is read from the trip's own compressed route, so the outward and the return choice are checked
//! one by one. After an outward A the return leg carries a preset transfer cell: a multimodal round trip.
//!
//! The runtime-level proof (permuted ids, changed costs, a removed edge, a new origin, a held-out graph and the
//! run-both cheat) is `crates/av-mods/tests/route_proof.rs`, over the same guests.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use av_mods::{ChoiceStore, Choices, ModId, ModPaths, ModStatus, Refused, site};
use av_sim::traffic_simulator::test_support::{
    CityDigest, LOT, LinkReport, PASSENGER_RAIL, ProofCity, ProofTrip, RAIL_NETWORK, ROAD_NETWORK, ROW_A, ROW_B, SIDE,
    offered_port_waits, route_cells,
};
use av_sim::traffic_simulator::trip_engine::{TRIP_FAILED, TRIP_ROUTED};
use avenue_mod_api::{ObjRef, QueryEvent, QueryTarget};
use sha2::{Digest as _, Sha256};

/// The mod sessions, the hooks they listen to and the engine's decision sites are the process's: one proof at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------------------------
// The guests.
// ---------------------------------------------------------------------------------------------

fn guest_root() -> PathBuf {
    std::env::current_dir()
        .expect("cargo test runs from the package directory")
        .join("../av-mods/tests/fixtures/route-guests")
}

fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/route-guests")
}

/// The guests the city proof boots: package member name, wasm file. The routers and the dashboard are the runtime
/// proof's guests; the freight pricer tolls the proof city's rail edge (the runtime proof's pricer tolls its own).
const GUESTS: [(&str, &str); 6] = [
    ("time-min", "time_min"),
    ("transfer-min", "transfer_min"),
    ("dashboard", "dashboard"),
    ("always-delegate", "always_delegate"),
    ("hardcoded", "hardcoded"),
    ("freight-pricing", "freight_pricing"),
];

fn build(manifest: &Path) {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(manifest)
        .arg("--target-dir")
        .arg(guest_target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "{} builds", manifest.display());
}

/// Builds the guests for wasm32 in the debug profile (once per test binary) and returns each one's bytes.
fn guests() -> &'static BTreeMap<&'static str, Vec<u8>> {
    static BUILT: OnceLock<BTreeMap<&'static str, Vec<u8>>> = OnceLock::new();
    BUILT.get_or_init(|| {
        build(&guest_root().join("Cargo.toml"));
        build(&guest_root().join("city/freight-pricing/Cargo.toml"));
        GUESTS
            .iter()
            .map(|&(member, file)| {
                let path = guest_target().join(format!("wasm32-unknown-unknown/debug/{file}.wasm"));
                (member, std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
            })
            .collect()
    })
}

#[derive(Clone, Copy)]
enum Role {
    /// Replaces the route slot with the `[[providers]]` row `name`.
    Provider(&'static str),
    Pricer,
    Observer,
}

fn role(member: &str) -> Role {
    match member {
        "transfer-min" => Role::Provider("fewest-changes"),
        "freight-pricing" => Role::Pricer,
        "dashboard" => Role::Observer,
        _ => Role::Provider("router"),
    }
}

/// Installs the wasm package `id` (API 1.3) holding the guest `member` in `mods_dir`.
fn install(mods_dir: &Path, id: &str, member: &str) {
    let tail = match role(member) {
        Role::Provider(name) => format!(
            "capabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"{name}\"\nreplaces = \
             \"traffic.routes@1\"\n"
        ),
        Role::Pricer => "capabilities = [\"transform-traffic-costs\"]\n".to_owned(),
        Role::Observer => "capabilities = [\"traffic\", \"ui\"]\n".to_owned(),
    };
    let manifest =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n{tail}");
    let file =
        std::fs::File::create(mods_dir.join(format!("{id}.{}", av_mods::names::PACKAGE_EXTENSION))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in
        [(av_mods::names::MANIFEST_FILE, manifest.as_bytes()), (av_mods::names::WASM_FILE, &guests()[member][..])]
    {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

// ---------------------------------------------------------------------------------------------
// Booting the game's mods and running the city.
// ---------------------------------------------------------------------------------------------

/// A temp mods folder and settings folder with the packages `(id, member)` installed, each switched on and trusted
/// in the player's saved choices.
struct Install {
    _dir: tempfile::TempDir,
    paths: ModPaths,
}

impl Install {
    fn new(packages: &[(&str, &str)]) -> Install {
        let dir = tempfile::tempdir().expect("a temp folder");
        let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("ModSettings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        for &(id, member) in packages {
            install(&paths.mods_dir, id, member);
            choices.set_enabled(ModId::new(id).expect("a valid id"), true);
            choices.set_trusted(format!("{id}@1.0.0"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("the choices are saved");
        Install { _dir: dir, paths }
    }

    /// Boots the game's mod system over the folders (`mod_boot::boot_with`, as the game starts) on this thread.
    fn boot(&self) -> Booted {
        let _ = avenue::mod_boot::boot_with(Vec::new(), Ok(self.paths.clone()));
        Booted
    }
}

/// A booted session on this thread; dropping it takes the session and the engine hooks back.
struct Booted;

impl Booted {
    fn status(&self, id: &str) -> ModStatus {
        site::with_mods(|mods| mods.rows().into_iter().find(|row| row.id.as_str() == id).map(|row| row.status))
            .flatten()
            .unwrap_or_else(|| panic!("{id} is listed"))
    }

    /// The lines the running mods show in the query tool (the dashboard shows the notices it received).
    fn query_lines(&self) -> Vec<(String, String)> {
        let query = QueryEvent { target: QueryTarget::Lot { id: ObjRef::from_raw(1) }, tooltip: false };
        site::with_session(|mods, world, orders| mods.query_lines(world, &query, orders))
            .expect("a session")
            .into_iter()
            .map(|line| (line.label, line.value))
            .collect()
    }
}

impl Drop for Booted {
    fn drop(&mut self) {
        av_mods::provider::offer_route_port(None);
        site::uninstall();
        avenue::mod_boot::release_engine_hooks();
    }
}

/// Which of the two routes a run committed, read from the traffic the pass put on the city.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// Through the freight station: rail traffic, none on B's road.
    A,
    /// By road: traffic on B's road, none on the rail.
    B,
    /// Neither or both: nothing committed, or something else.
    Other,
}

/// What a city run left.
#[derive(Clone, Debug, PartialEq)]
struct Outcome {
    route: Route,
    states: Vec<u8>,
    link: Option<LinkReport>,
    digest: CityDigest,
    /// The dashboard's lines, if it was installed.
    lines: Vec<(String, String)>,
}

fn committed_route(city: &ProofCity) -> Route {
    let rail: f32 =
        (0..SIDE).flat_map(|x| (0..SIDE).map(move |z| (x, z))).map(|(x, z)| city.traffic(RAIL_NETWORK, x, z)).sum();
    let road_b: f32 = (0..SIDE).map(|x| city.traffic(ROAD_NETWORK, x, ROW_B)).sum();
    match (rail > 0.0, road_b > 0.0) {
        (true, false) => Route::A,
        (false, true) => Route::B,
        _ => Route::Other,
    }
}

/// Opens the proof city (as a replay does when `deterministic`, else as a player's run with the trip worker), lets
/// the game offer it the route port of the booted session (`mod_boot::city_ready`), runs one re-route pass and reads
/// what it committed. The city is closed again afterwards.
fn run_city(booted: &Booted, deterministic: bool) -> Outcome {
    let ms = if deterministic { 0.0 } else { 60_000.0 };
    let city = ProofCity::open(deterministic);
    avenue::mod_boot::city_ready();
    city.reroute(ms);
    let (route, states, digest) = (committed_route(&city), city.trip_states(), city.digest());
    // The notices of a pass are delivered at the next observation boundary, the start of the next work call: one more
    // pass, in which no trip waits for a re-route, so nothing is asked and nothing is committed.
    city.reroute(ms);
    let outcome = Outcome { route, states, link: city.link(), digest, lines: booted.query_lines() };
    city.close();
    outcome
}

/// Boots `packages` on a fresh thread (its own session, provider cache and thread state), runs the city once and
/// returns what it committed.
fn fresh_run(packages: &'static [(&'static str, &'static str)], deterministic: bool) -> Outcome {
    let install = Install::new(packages);
    std::thread::scope(|s| {
        s.spawn(|| {
            let booted = install.boot();
            run_city(&booted, deterministic)
        })
        .join()
        .expect("the run ends")
    })
}

// ---------------------------------------------------------------------------------------------
// The proof's checks.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Objective {
    Time,
    Transfers,
}

/// The audit of an honest provider run: the provider was bound and decided the trip itself (no delegation, no
/// refusal, no pause, no native search), the trip was routed, and the route the city carries is the objective's.
/// The error names the first failed rule.
fn audit(outcome: &Outcome, expected: Route) -> Result<(), String> {
    let link = outcome.link.as_ref().ok_or("unbound: no route link was bound")?;
    if let Some(why) = &link.paused {
        return Err(format!("paused: {why}"));
    }
    if link.delegated != 0 {
        return Err(format!("delegated: {} legs", link.delegated));
    }
    if link.invalid != 0 || link.native_searches != 0 {
        return Err(format!("invalid: {} refused, {} native searches", link.invalid, link.native_searches));
    }
    if link.requests != 1 {
        return Err(format!("requests: {} for one eligible leg", link.requests));
    }
    if outcome.states != [TRIP_ROUTED] {
        return Err(format!("unrouted: trip states {:?}", outcome.states));
    }
    if outcome.route != expected {
        return Err(format!("route: committed {:?}, the objective's is {expected:?}", outcome.route));
    }
    Ok(())
}

fn expected(objective: Objective) -> Route {
    match objective {
        Objective::Time => Route::A,
        Objective::Transfers => Route::B,
    }
}

/// The dashboard line of a notice as the host measured the committed route.
fn notice_line(link: &LinkReport, cost_ms: u64, transfers: u32) -> String {
    format!("system={} edges=3 cost_ms={cost_ms} transfers={transfers}", link.system)
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------------------------------------
// The tests.
// ---------------------------------------------------------------------------------------------

/// Behaviour: the time-minimising package, installed alone and booted by the game, holds the slot; the game offers
/// its port at city open, the first trip pass binds it, and the city commits route A (rail traffic, two transfers),
/// asked once and answered without delegation. Then, after the city is closed and the session booted again from the
/// installed packages (a reload), a reopened city commits the same route and the same city, byte for byte.
/// Why: "the first package minimizes time and returns A"; "re-run after save and reload".
#[test]
fn the_time_router_commits_a_and_again_after_a_reload() {
    let _turn = turn();
    let install = Install::new(&[("fastest", "time-min")]);
    std::thread::scope(|s| {
        s.spawn(|| {
            let booted = install.boot();
            assert_eq!(booted.status("fastest"), ModStatus::Loaded(av_mods::RunState::Running));
            let first = run_city(&booted, true);
            audit(&first, expected(Objective::Time)).expect("the time router passes");
            drop(booted);

            let booted = install.boot();
            let again = run_city(&booted, true);
            audit(&again, expected(Objective::Time)).expect("the time router passes after the reload");
            assert_eq!(again.digest, first.digest, "the reloaded run commits the same city");
            assert_eq!(again.link.as_ref().map(|l| l.system), first.link.as_ref().map(|l| l.system));
        })
        .join()
        .expect("the run ends");
    });
}

/// Behaviour: the separately written transfer-minimising package, run the same way with the same engine build,
/// commits route B (road traffic, no rail): the slot's owner, not the engine, chose the route.
/// Why: "a second implementation using only the public SDK minimizes transfers and returns B".
#[test]
fn the_transfer_router_commits_b() {
    let _turn = turn();
    let outcome = fresh_run(&[("fewest", "transfer-min")], true);
    audit(&outcome, expected(Objective::Transfers)).expect("the transfer router passes");
}

/// Behaviour: with the freight pricer installed next to the time router, the pricer is asked before the city's
/// first publication and its five minutes on A's rail leg (A 900,000 > B 840,000) make the time router commit B.
/// Why: "a third package adds a five-minute penalty to A before selection. The time-minimizing provider must now
/// choose B."
#[test]
fn the_pricer_moves_the_time_router_to_b() {
    let _turn = turn();
    let outcome = fresh_run(&[("fastest", "time-min"), ("tolls", "freight-pricing")], true);
    audit(&outcome, Route::B).expect("the priced time router passes with B");
}

/// Behaviour: the dashboard package receives exactly one `RouteCommitted` for the one committed trip, carrying the
/// committed route as the host measured it (3 edges, 600,000 milli-cost, two transfers for A; 840,000 and none once
/// priced to B), and nothing for the pass that committed nothing new.
/// Why: "a dashboard receives a single committed result".
#[test]
fn the_dashboard_receives_one_notice_for_the_committed_trip() {
    let _turn = turn();
    for (packages, cost, transfers) in [
        (&[("fastest", "time-min"), ("watch", "dashboard")][..], 600_000, 2),
        (&[("fastest", "time-min"), ("tolls", "freight-pricing"), ("watch", "dashboard")][..], 840_000, 0),
    ] {
        let packages: &'static [(&'static str, &'static str)] = Box::leak(packages.to_vec().into_boxed_slice());
        let outcome = fresh_run(packages, true);
        let link = outcome.link.clone().expect("a link");
        assert_eq!(outcome.lines.len(), 1, "exactly one notice: {:?}", outcome.lines);
        let (label, value) = &outcome.lines[0];
        assert_eq!(label, "request 1");
        assert!(value.ends_with(&notice_line(&link, cost, transfers)), "{value}");
        assert!(value.contains("sequence=1"), "{value}");
    }
}

/// Behaviour: both routers installed claim the slot; the game refuses both, each naming the other, offers the city
/// no route port, and the game's own search decides the trip with no link bound.
/// Why: "test each provider alone and then a conflicting pair"; a pair is refused visibly, never a silent winner.
#[test]
fn two_routers_are_both_refused_by_name() {
    let _turn = turn();
    let install = Install::new(&[("a-fastest", "time-min"), ("b-fewest", "transfer-min")]);
    std::thread::scope(|s| {
        s.spawn(|| {
            let booted = install.boot();
            let contested = |with: &str| {
                ModStatus::Refused(Refused::SystemContested {
                    name: "traffic.routes@1".to_owned(),
                    with: vec![ModId::new(with).expect("an id")],
                })
            };
            assert_eq!(booted.status("a-fastest"), contested("b-fewest"));
            assert_eq!(booted.status("b-fewest"), contested("a-fastest"));
            let city = ProofCity::open(true);
            avenue::mod_boot::city_ready();
            assert!(!offered_port_waits(), "nothing holds the slot: no port is offered");
            city.reroute(60_000.0);
            assert!(city.link().is_none(), "no link is bound");
            // The game's own search decided the trip (nothing waits for a paused claim). It finds no route in this
            // synthetic city; the provider runs above do not depend on the native search.
            assert_eq!(city.trip_states(), [TRIP_FAILED], "the game's own search ran");
            city.close();
        })
        .join()
        .expect("the run ends");
    });
}

/// Behaviour: the adversarial guests fail the proof's audit at city level, each for its named reason: the
/// always-delegate guest is caught by `delegated`, and the hardcoded route (the runtime fixture's edges, which this
/// city does not have) is refused by the host's validator, pausing the link, and commits nothing.
/// Why: "an always-delegate guest, a hardcoded route ... must fail the suite".
#[test]
fn the_adversarial_guests_fail_the_audit() {
    let _turn = turn();
    let delegate = fresh_run(&[("lazy", "always-delegate")], true);
    let why = audit(&delegate, Route::A).expect_err("always-delegate is caught");
    assert!(why.starts_with("delegated:"), "{why}");

    let hardcoded = fresh_run(&[("canned", "hardcoded")], true);
    let why = audit(&hardcoded, Route::A).expect_err("the hardcoded route is caught");
    assert!(why.starts_with("paused:") && why.contains("request 1"), "{why}");
    assert_eq!(hardcoded.route, Route::Other, "nothing was committed");
    assert_ne!(hardcoded.states, [TRIP_ROUTED]);
}

/// Behaviour: a player's run (the trip worker on its own thread, the provider called from it) commits exactly the
/// city of a replay run (inline): trips, traffic, lot capacity, statistics and counters each compared on their own,
/// the dashboard's notice too, and the replay hash of the whole digest.
/// Why: "compare currency, capacity, statistics, route events and replay hashes separately from the chosen route".
#[test]
fn the_worker_and_the_replay_commit_the_same_city() {
    let _turn = turn();
    const PACKAGES: &[(&str, &str)] = &[("fastest", "time-min"), ("watch", "dashboard")];
    let replay = fresh_run(PACKAGES, true);
    let worker = fresh_run(PACKAGES, false);
    audit(&replay, Route::A).expect("the replay passes");
    audit(&worker, Route::A).expect("the worker passes");
    let (r, w) = (&replay.digest, &worker.digest);
    assert_eq!(w.trips, r.trips, "trips");
    assert_eq!(w.traffic, r.traffic, "traffic");
    assert_eq!(w.edge_densities, r.edge_densities, "edge densities");
    assert_eq!(w.capacities, r.capacities, "capacity");
    assert_eq!(w.destinations, r.destinations, "destinations");
    assert_eq!(w.statistics, r.statistics, "statistics");
    assert_eq!(w.counters, r.counters, "counters");
    // The city generation names the opened city (each run opens its own); the rest of a notice is the replay's.
    let events = |o: &Outcome| -> Vec<(String, String)> {
        o.lines
            .iter()
            .map(|(label, value)| (label.clone(), value.split_once(' ').expect("fields").1.to_owned()))
            .collect()
    };
    assert_eq!(replay.lines.len(), 1, "{:?}", replay.lines);
    assert_eq!(events(&worker), events(&replay), "route events");
    assert_eq!(sha256(format!("{w:?}").as_bytes()), sha256(format!("{r:?}").as_bytes()), "replay hash");
}

/// Which route one leg of the commute took, read from its compressed route: A rides the passenger train on row A, B
/// drives on row B only.
fn leg_route(route: &[u8]) -> Route {
    if route.is_empty() {
        return Route::Other;
    }
    let cells = route_cells(route);
    let train = cells.iter().any(|c| i32::from(c.2) == PASSENGER_RAIL);
    if train && cells.iter().all(|c| c.1 == ROW_A) {
        Route::A
    } else if !train && cells.iter().all(|c| c.1 == ROW_B) {
        Route::B
    } else {
        Route::Other
    }
}

/// What a commute run left: the route of each leg, the trip state, the link and the city.
#[derive(Debug, PartialEq)]
struct Commute {
    legs: (Route, Route),
    states: Vec<u8>,
    link: Option<LinkReport>,
    digest: CityDigest,
}

/// Boots `packages` on a fresh thread, opens the commute city (a replay when `deterministic`, else a player's run),
/// lets the game offer the port, runs one re-route pass and reads both legs from the trip.
fn fresh_commute(packages: &'static [(&'static str, &'static str)], deterministic: bool) -> Commute {
    let install = Install::new(packages);
    std::thread::scope(|s| {
        s.spawn(|| {
            let _booted = install.boot();
            let city = ProofCity::open_with(deterministic, ProofTrip::Commute);
            avenue::mod_boot::city_ready();
            city.reroute(if deterministic { 0.0 } else { 60_000.0 });
            let (outward, back) = city.routes().pop().expect("one trip");
            let run = Commute {
                legs: (leg_route(&outward), leg_route(&back)),
                states: city.trip_states(),
                link: city.link(),
                digest: city.digest(),
            };
            city.close();
            run
        })
        .join()
        .expect("the run ends")
    })
}

/// Behaviour: in the commute city, the time-minimising package commits A on the outward leg and A again on the
/// return leg (whose preset transfer cell makes it a multimodal leg), and the transfer-minimising package commits B
/// both ways: two requests each, no delegation, no native search, no refusal. A player's run commits the same city
/// as the replay.
/// Why: packet 5B: round trips and their transfer legs go to the provider in production, and the slot's owner, not
/// the engine, chooses each leg.
#[test]
fn the_routers_choose_differently_on_both_legs_of_a_round_trip() {
    let _turn = turn();
    const FASTEST: &[(&str, &str)] = &[("fastest", "time-min")];
    const FEWEST: &[(&str, &str)] = &[("fewest", "transfer-min")];
    for (packages, objective) in [(FASTEST, Objective::Time), (FEWEST, Objective::Transfers)] {
        let route = expected(objective);
        let replay = fresh_commute(packages, true);
        let link = replay.link.as_ref().expect("the provider's link is bound");
        assert_eq!(link.paused, None, "{objective:?}");
        assert_eq!(
            (link.requests, link.delegated, link.invalid, link.native_searches),
            (2, 0, 0, 0),
            "{objective:?}: the outward and the return leg, both answered by the provider"
        );
        assert_eq!(replay.states, [TRIP_ROUTED], "{objective:?}");
        assert_eq!(replay.legs, (route, route), "{objective:?}: the objective's route on both legs");
        let worker = fresh_commute(packages, false);
        assert_eq!(worker.digest, replay.digest, "{objective:?}: the worker commits the replay's city");
        assert_eq!(worker.legs, replay.legs, "{objective:?}");
    }
}

/// Records what the proof ran against: the engine commit, the SDK sources, the fixture city (its source and its
/// state before any pass) and each guest's wasm, in `target/route-guests/city-proof.json`.
#[test]
fn the_city_proof_inputs_are_recorded() {
    let _turn = turn();
    let root = std::env::current_dir().expect("cargo test runs from the package directory").join("../..");
    let head = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&root)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let mut sdk = Sha256::new();
    let mut files = Vec::new();
    let mut stack = vec![root.join("crates/mod-api/src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("the SDK sources").map(|e| e.expect("an entry").path()) {
            if entry.is_dir() { stack.push(entry) } else { files.push(entry) }
        }
    }
    files.sort();
    for file in &files {
        sdk.update(file.strip_prefix(&root).expect("inside").to_string_lossy().as_bytes());
        sdk.update(std::fs::read(file).expect("a source"));
    }
    let sdk: String = sdk.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let fixture_source = std::fs::read(root.join("crates/av-sim/src/traffic_simulator/test_support.rs")).expect("read");
    let initial = std::thread::spawn(|| format!("{:?}", ProofCity::open(true).digest())).join().expect("opens");
    let mut json = format!(
        "{{\n  \"engine\": \"{head}\",\n  \"sdk\": \"{sdk}\",\n  \"fixture_source\": \"{}\",\n  \"fixture_state\": \
         \"{}\",\n  \"lot\": [{}, {}, {}, {}],\n  \"guests\": {{\n",
        sha256(&fixture_source),
        sha256(initial.as_bytes()),
        LOT.0,
        LOT.1,
        LOT.2,
        LOT.3
    );
    let lines: Vec<String> =
        guests().iter().map(|(member, bytes)| format!("    \"{member}\": \"{}\"", sha256(bytes))).collect();
    json.push_str(&lines.join(",\n"));
    json.push_str("\n  }\n}\n");
    std::fs::write(guest_target().join("city-proof.json"), &json).expect("the record is written");
    println!("{json}");
    assert_eq!(head.len(), 40, "the engine commit is known");
    assert_eq!(guests().len(), GUESTS.len());
}
