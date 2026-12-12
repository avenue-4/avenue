//! Packet 6.4: one mod that combines traffic, economy, UI and its own saved data, extended by another mod through a
//! versioned interface. Both are real wasm packages, built from their own crates and booted through `Mods::load`:
//!
//! * `tests/fixtures/transit-authority` provides `transit.fares@1`. It counts the riders of the commute trips
//!   (traffic), prices the bus edge of the route search by the bus fare (hook 77, traffic), posts the month's fare
//!   revenue as one balanced ledger transaction (economy), shows a panel with a "raise the bus fare" button and query
//!   lines (UI), keeps its fare table, live discount rules and ridership in its city record (saved data), publishes
//!   its fare table as the interface's read model and takes discount rules (message kind 1) from its users.
//! * `tests/fixtures/student-discount` uses `transit.fares@1` (a required dependency): it sends one discount rule
//!   from its settings when it is enabled, when its settings change and on every tick (the rule's lease), and shows a
//!   panel.
//!
//! Every expected number below is written again from the guests' crate docs, not from their code:
//! * base fares: bus (travel type 2) 4, rail (travel type 3) 6; a trip pays the fare of every fared type its route
//!   uses, once per commuter; a rule takes `off` percent from one type's fare (truncated), the largest rule wins;
//! * the bus edge (4014) costs one minute (60 000 milli-cost) per unit of the bus fare in force;
//! * a rule lives while its sender renews it at every tick boundary: one boundary without it and it is gone;
//! * the month's ledger transaction is `transit_fares`: city funds `+revenue`, the `riders` account `-revenue`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{ModControl, ModId, ModStatus, Mods, SavedRecord, SkipReason, Timing, UiInput};
use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::{
    CellXZ, Command, CommuteTripEvent, CostDelta, Date, EconomyCommand, MonthEvent, NetworkKind, QueryEvent, QueryLine,
    QueryTarget, RouteCostTransformEvent, TickEvent,
};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;

use crate::support::{Bare, load, paths};

const AUTHORITY: &str = "transit-authority";
const STUDENT: &str = "student-discount";
const FARES: &str = "transit.fares";

/// The bus edge the authority prices, and its milli-cost per unit of fare.
const BUS_EDGE: u32 = 4014;
const MS_PER_FARE: i32 = 60_000;

// ---------------------------------------------------------------------------------------------
// The guests, built for wasm32 from their own crates.
// ---------------------------------------------------------------------------------------------

fn fixture(name: &str) -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("tests/fixtures").join(name)
}

fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/combined-guests")
}

/// Builds the guest crate `name` for wasm32 in the debug profile into `target/combined-guests` and answers its
/// module.
fn build(name: &str) -> Vec<u8> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(fixture(name).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(guest_target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the guest {name} builds");
    let path = guest_target().join(format!("wasm32-unknown-unknown/debug/{}.wasm", name.replace('-', "_")));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let digest = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    eprintln!("{name}.wasm sha256 {digest} ({} bytes)", bytes.len());
    bytes
}

/// Each guest's module, built once per test binary.
fn guest(name: &str) -> &'static [u8] {
    static AUTHORITY_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    static STUDENT_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = if name == AUTHORITY { &AUTHORITY_WASM } else { &STUDENT_WASM };
    cell.get_or_init(|| build(name))
}

/// A package to install: the guest, the file it is installed as, and its manifest fragment (the crate's own
/// `mod.toml` unless replaced).
struct Package {
    name: &'static str,
    file: &'static str,
    fragment: Option<String>,
}

fn package(name: &'static str) -> Package {
    Package { name, file: name, fragment: None }
}

/// Installs a package: the identity lines over the manifest fragment, and the guest's module.
fn install(dir: &Path, package: &Package) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let fragment = package.fragment.clone().unwrap_or_else(|| {
        std::fs::read_to_string(fixture(package.name).join("mod.toml")).expect("the guest has a manifest")
    });
    let name = package.name;
    let manifest = format!("id = \"{name}\"\nname = \"{name}\"\nversion = \"1.0.0\"\n{fragment}");
    let file = std::fs::File::create(mods_dir.join(format!("{}.{PACKAGE_EXTENSION}", package.file))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, guest(name))] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// The packages installed in `dir` with the ones in `enabled` on, loaded deterministic, told they are enabled (as
/// the game does when it finishes booting), then a city opened with `records`.
fn boot(dir: &Path, packages: &[Package], enabled: &[&str], records: Vec<SavedRecord>) -> Mods {
    for package in packages {
        install(dir, package);
    }
    let mut mods = load(dir, Vec::new(), enabled, Timing::Deterministic);
    let mut out = Vec::new();
    mods.notify_enabled(&Bare, &mut out);
    mods.city_opened(records);
    mods
}

/// Both packages installed and on, in a fresh city.
fn boot_both(dir: &Path) -> Mods {
    let mods = boot(dir, &[package(AUTHORITY), package(STUDENT)], &[AUTHORITY, STUDENT], Vec::new());
    assert!(mods.is_running(AUTHORITY) && mods.is_running(STUDENT), "{:?} {:?}", mods.rows(), mods.problems());
    mods
}

/// The authority alone, in a city opened with `records`.
fn boot_authority(dir: &Path, records: Vec<SavedRecord>) -> Mods {
    let mods = boot(dir, &[package(AUTHORITY)], &[AUTHORITY], records);
    assert!(mods.is_running(AUTHORITY), "{:?} {:?}", mods.rows(), mods.problems());
    mods
}

// ---------------------------------------------------------------------------------------------
// The game's side: ticks, trips, months, the route search, the UI.
// ---------------------------------------------------------------------------------------------

/// One simulator tick; the mods that queued commands for the game, in order.
fn tick(mods: &mut Mods) -> Vec<String> {
    let mut out = Vec::new();
    mods.tick(&Bare, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    out.into_iter().map(|order| order.owner.as_str().to_owned()).collect()
}

/// One routed commute trip of `commuters` over cells of the travel types `modes`.
fn trip(mods: &mut Mods, commuters: u32, modes: &[u8]) {
    let route: Vec<CellXZ> = (0..).zip(modes).map(|(x, _)| CellXZ { x, z: 0 }).collect();
    let mut event = CommuteTripEvent {
        origin: CellXZ { x: 0, z: 0 },
        destination: CellXZ { x: 9, z: 0 },
        found: !modes.is_empty(),
        route,
        modes: modes.to_vec(),
        commuters,
        cost: 1.0,
    };
    let mut out = Vec::new();
    mods.commute_trip(&Bare, &mut event, &mut out);
}

/// Trip A: 10 commuters by bus.
fn trip_a(mods: &mut Mods) {
    trip(mods, 10, &[0, 2, 2, 0]);
}

/// Trips B to E: 5 by rail, 3 by bus then rail, 7 by car (no fare), 4 whose route was not found.
fn trips_b_to_e(mods: &mut Mods) {
    trip(mods, 5, &[0, 3, 3, 1]);
    trip(mods, 3, &[2, 2, 3, 3]);
    trip(mods, 7, &[1, 1]);
    trip(mods, 4, &[]);
}

/// The documented month of trips A to E.
fn month_of_trips(mods: &mut Mods) {
    trip_a(mods);
    trips_b_to_e(mods);
}

/// The revenue of trips A to E with bus fare `bus` and rail fare `rail`: `10 bus + 5 rail + 3 (bus + rail)`.
fn revenue(bus: i64, rail: i64) -> i64 {
    10 * bus + 5 * rail + 3 * (bus + rail)
}

/// One monthly pass; the ledger transactions the mods queued, each checked balanced.
fn month(mods: &mut Mods) -> Vec<LedgerTransaction> {
    let mut out = Vec::new();
    mods.month(&Bare, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter()
        .filter_map(|order| match order.command {
            Command::Economy(EconomyCommand::PostLedger { transaction }) => {
                assert_eq!(order.owner.as_str(), AUTHORITY);
                assert_eq!(transaction.check(), Ok(()));
                Some(transaction)
            }
            _ => None,
        })
        .collect()
}

/// The transaction of a month's fare revenue `amount`.
fn fares_posted(amount: i64) -> LedgerTransaction {
    LedgerTransaction {
        line: "transit_fares".to_owned(),
        entries: vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount },
            LedgerEntry { account: LedgerAccount::Mod { name: "riders".to_owned() }, amount: -amount },
        ],
    }
}

/// The cost adjustments the route slot gathers before publishing an inputs revision (hook 77).
fn route_costs(mods: &mut Mods) -> Vec<(String, Vec<CostDelta>)> {
    let event = RouteCostTransformEvent { city: 1, graph: 1, inputs: 1 };
    let mut out = Vec::new();
    mods.route_cost_transform(&Bare, &event, &mut out)
        .into_iter()
        .map(|(id, deltas)| (id.to_string(), deltas))
        .collect()
}

/// The bus edge priced at a bus fare of `fare`.
fn bus_edge_at(fare: i32) -> Vec<(String, Vec<CostDelta>)> {
    vec![(AUTHORITY.to_owned(), vec![CostDelta { edge: BUS_EDGE, delta_ms: fare * MS_PER_FARE }])]
}

/// The authority's read model of `transit.fares@1`, as text.
fn read_model(mods: &Mods) -> Option<String> {
    mods.interface_read_model(AUTHORITY, FARES, 1).map(|(_, bytes)| String::from_utf8(bytes.to_vec()).expect("text"))
}

/// The lines the mods add to the query of a road cell.
fn query_lines(mods: &mut Mods) -> Vec<QueryLine> {
    let event = QueryEvent {
        target: QueryTarget::Network { cell: CellXZ { x: 3, z: 4 }, kind: NetworkKind::Road },
        tooltip: false,
    };
    let mut out = Vec::new();
    mods.query_lines(&Bare, &event, &mut out)
}

fn line(label: &str, value: &str) -> QueryLine {
    QueryLine { section: "Transit".to_owned(), label: label.to_owned(), value: value.to_owned() }
}

/// The authority's query lines with a bus fare of `now` (base `base`) and `riders` riders so far.
fn transit_lines(now: i64, base: i64, riders: u64) -> Vec<QueryLine> {
    vec![line("Bus fare", &format!("{now} (base {base})")), line("Riders", &riders.to_string())]
}

/// The (owner, panel id) of every registered panel.
fn panels(mods: &Mods) -> Vec<(String, String)> {
    mods.ui_state().panels().iter().map(|panel| (panel.owner.to_string(), panel.spec.id.clone())).collect()
}

/// Writes the student discount's settings file and tells the runtime it changed, as the launcher does.
fn set_student_settings(dir: &Path, mods: &mut Mods, text: &str) {
    let settings = paths(dir).settings_dir.join(format!("{STUDENT}.toml"));
    std::fs::write(settings, text).expect("the settings file is written");
    assert!(mods.control().send(ModControl::SettingsChanged(STUDENT.to_owned())));
    let mut out = Vec::new();
    assert_eq!(mods.drain_control_in(&Bare, &mut out), 1);
}

// ---------------------------------------------------------------------------------------------
// The proofs.
// ---------------------------------------------------------------------------------------------

/// Behaviour: the authority alone charges the documented fares: a month of trips A to E posts one balanced
/// `transit_fares` transaction of 100 to the city funds. Saved halfway through the next month (after trip A) and
/// opened again, the fares of trip A are still owed and the riders still counted: the reopened month posts 100 and
/// the query shows 36 riders, while a city opened without the record posts only the 60 of trips B to E.
/// Why: plan Done-when 3 (economy + own saved data); the state lives in the city record, not in the instance.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn fares_move_funds_and_survive_reload() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot_authority(dir.path(), Vec::new());
    tick(&mut mods);
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(revenue(4, 6))]);
    assert_eq!(revenue(4, 6), 100);
    assert_eq!(month(&mut mods), [], "a month without trips posts nothing");
    trip_a(&mut mods);
    let records = mods.city_saving();
    trips_b_to_e(&mut mods);
    let unsaved = month(&mut mods);
    assert_eq!(unsaved, [fares_posted(100)]);

    let reopened_dir = tempfile::tempdir().expect("a temp folder");
    let mut reopened = boot_authority(reopened_dir.path(), records);
    tick(&mut reopened);
    assert_eq!(query_lines(&mut reopened), transit_lines(4, 4, 18 + 10), "the riders of month 1 and trip A");
    trips_b_to_e(&mut reopened);
    assert_eq!(month(&mut reopened), unsaved, "the reopened month posts what the unsaved city posts");
    assert_eq!(query_lines(&mut reopened), transit_lines(4, 4, 36));

    let fresh_dir = tempfile::tempdir().expect("a temp folder");
    let mut fresh = boot_authority(fresh_dir.path(), Vec::new());
    tick(&mut fresh);
    trips_b_to_e(&mut fresh);
    assert_eq!(month(&mut fresh), [fares_posted(60)], "without the record trip A was never charged");
}

/// Behaviour: the authority's panel is shown; its button raises the bus fare from 4 to 5, which moves the bus edge's
/// route cost from 4 to 5 minutes, the month's revenue to 113 and the query line; the raised fare is in the city
/// record and comes back after a reload.
/// Why: Done-when 3 (UI + traffic + saved data): a UI action changes the game and is saved.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn the_panel_raises_the_bus_fare_and_the_raise_is_saved() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot_authority(dir.path(), Vec::new());
    assert_eq!(panels(&mods), [(AUTHORITY.to_owned(), "fares".to_owned())]);
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(4));
    let owner = ModId::new(AUTHORITY).expect("a valid id");
    let mut out = Vec::new();
    let press = UiInput::Button { panel: "fares".to_owned(), widget: "raise".to_owned() };
    assert!(mods.ui_input(&Bare, &owner, &press, &mut out), "the button is the authority's");
    assert_eq!(route_costs(&mut mods), bus_edge_at(5));
    assert_eq!(query_lines(&mut mods), transit_lines(5, 5, 0));
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(revenue(5, 6))]);
    assert_eq!(revenue(5, 6), 113);

    let records = mods.city_saving();
    let reopened_dir = tempfile::tempdir().expect("a temp folder");
    let mut reopened = boot_authority(reopened_dir.path(), records);
    assert_eq!(route_costs(&mut reopened), bus_edge_at(5), "the raised fare is saved");
    month_of_trips(&mut reopened);
    assert_eq!(month(&mut reopened), [fares_posted(113)]);
}

/// Behaviour: with the student discount on, its rule (bus, 50 % off) reaches the authority at the next tick
/// boundary: before the first tick a bus trip still pays 4, after it the bus fare is 2, the bus edge costs 2 minutes,
/// the read model lists the rule and the month of trips A to E posts 74 instead of 100 (the bus half of the bus
/// revenue, 26, comes off). A settings change to 25 % takes effect at the next tick: bus fare 3, revenue 87.
/// Why: Done-when 3 (extended by another mod through a versioned interface); the extension changes the game only
/// through typed messages the base applies itself.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn the_extension_changes_fares() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot_both(dir.path());
    assert_eq!(
        panels(&mods),
        [(AUTHORITY.to_owned(), "fares".to_owned()), (STUDENT.to_owned(), "discount".to_owned())]
    );
    trip_a(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(40)], "the rule waits for the next tick boundary");
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(2));
    assert_eq!(query_lines(&mut mods), transit_lines(2, 4, 10));
    tick(&mut mods);
    let model = read_model(&mods).expect("the authority publishes its fare table");
    assert!(model.contains("fare mode=2 base=4 now=2\n"), "{model}");
    assert!(model.contains("rule from=student-discount mode=2 off=50\n"), "{model}");
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(revenue(2, 6))]);
    assert_eq!(revenue(2, 6), 74);
    assert_eq!(revenue(4, 6) - revenue(2, 6), (10 + 3) * 4 / 2, "half of the bus revenue comes off");

    set_student_settings(dir.path(), &mut mods, "percent = 25\n");
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(74)], "the new rule waits for the next tick boundary");
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(3));
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(revenue(3, 6))]);
    assert_eq!(revenue(3, 6), 87);
}

/// Behaviour: switching the student discount off live leaves its rule unrenewed: at the next tick the authority
/// drops it, the bus fare is 4 again, the bus edge costs 4 minutes, the month posts 100, and from the boundary after
/// that the read model no longer lists the rule. The authority keeps running and charging.
/// Why: contract failure matrix (an extension that goes away takes its effect with it, the base keeps working).
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn disabling_the_extension_restores_base_fares_next_tick() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot_both(dir.path());
    tick(&mut mods);
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(2));
    let mut out = Vec::new();
    mods.disable_live_in(&Bare, STUDENT, &mut out).expect("the discount goes off");
    assert!(!mods.is_running(STUDENT));
    assert!(mods.is_running(AUTHORITY), "the base keeps running");
    assert_eq!(panels(&mods), [(AUTHORITY.to_owned(), "fares".to_owned())]);
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(4), "the rule is gone at the next tick");
    assert_eq!(query_lines(&mut mods), transit_lines(4, 4, 0));
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), [fares_posted(100)]);
    tick(&mut mods);
    let model = read_model(&mods).expect("the authority still publishes");
    assert!(model.contains("fare mode=2 base=4 now=4\n"), "{model}");
    assert!(!model.contains("rule "), "{model}");
}

/// Behaviour: without the authority the student discount never runs. Off at the start: the discount is skipped as
/// its dependency is not enabled; with an authority that does not provide `transit.fares@1`, skipped with
/// `MissingInterface`. Switched off live: the discount goes down with it, both panels go, no mod queues anything,
/// no route cost, no ledger and no read model remain.
/// Why: contract section 6.3a (a required interface without its provider refuses the user, never half-runs it).
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn disabling_the_base_refuses_the_extension() {
    let status =
        |mods: &Mods, id: &str| mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("a row").status;

    let off_dir = tempfile::tempdir().expect("a temp folder");
    let mut off = boot(off_dir.path(), &[package(AUTHORITY), package(STUDENT)], &[STUDENT], Vec::new());
    assert_eq!(
        status(&off, STUDENT),
        ModStatus::Skipped(SkipReason::DependencyNotEnabled { dep: ModId::new(AUTHORITY).expect("an id") })
    );
    assert!(!off.is_running(STUDENT));
    assert_eq!(off.log_lines(STUDENT), Vec::<&str>::new(), "it never sent a rule");
    assert_eq!(panels(&off), Vec::<(String, String)>::new());
    assert_eq!(tick(&mut off), Vec::<String>::new());

    let bare_authority = std::fs::read_to_string(fixture(AUTHORITY).join("mod.toml"))
        .expect("a manifest")
        .replace("[[interfaces]]\nprovides = \"transit.fares@1\"\n", "");
    let missing_dir = tempfile::tempdir().expect("a temp folder");
    let not_providing = Package { name: AUTHORITY, file: AUTHORITY, fragment: Some(bare_authority) };
    let missing = boot(missing_dir.path(), &[not_providing, package(STUDENT)], &[AUTHORITY, STUDENT], Vec::new());
    assert_eq!(
        status(&missing, STUDENT),
        ModStatus::Skipped(SkipReason::MissingInterface { interface: FARES.to_owned(), major: 1 })
    );
    assert!(missing.is_running(AUTHORITY));

    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot_both(dir.path());
    tick(&mut mods);
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(2), "the discount is in force before the base goes");
    assert_eq!(panels(&mods).len(), 2);
    let mut out = Vec::new();
    mods.disable_live_in(&Bare, AUTHORITY, &mut out).expect("the authority goes off");
    assert!(!mods.is_running(AUTHORITY));
    assert!(!mods.is_running(STUDENT), "the discount goes down with its provider");
    assert_eq!(panels(&mods), Vec::<(String, String)>::new());
    assert_eq!(tick(&mut mods), Vec::<String>::new());
    assert_eq!(tick(&mut mods), Vec::<String>::new());
    assert_eq!(route_costs(&mut mods), Vec::new());
    month_of_trips(&mut mods);
    assert_eq!(month(&mut mods), []);
    assert_eq!(read_model(&mods), None, "the read model goes with its provider, with no mod left running");
}

/// One scenario with both packages installed under the given file names: the load order, the route cost and read
/// model after two ticks, and the month's ledger.
fn scenario(authority_file: &'static str, student_file: &'static str) -> (Vec<String>, String, Vec<LedgerTransaction>) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let packages = [
        Package { name: AUTHORITY, file: authority_file, fragment: None },
        Package { name: STUDENT, file: student_file, fragment: None },
    ];
    let mut mods = boot(dir.path(), &packages, &[AUTHORITY, STUDENT], Vec::new());
    tick(&mut mods);
    tick(&mut mods);
    assert_eq!(route_costs(&mut mods), bus_edge_at(2));
    month_of_trips(&mut mods);
    let order = mods.load_order().iter().map(ModId::to_string).collect();
    (order, read_model(&mods).expect("a read model"), month(&mut mods))
}

/// Behaviour: the packages found in either order (the extension's file first, or the base's) give the same load
/// order, read model and ledger.
/// Why: contract failure matrix row 2; the outcome depends on the declared dependency, never on discovery order.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn swap_discovery_order_same_outcome() {
    let base_first = scenario("a-transit", "z-student");
    let extension_first = scenario("z-transit", "a-student");
    assert_eq!(base_first.0, [AUTHORITY, STUDENT]);
    assert_eq!(base_first.2, [fares_posted(74)]);
    assert_eq!(base_first, extension_first);
}
