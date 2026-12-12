//! WASM mod runtime benchmarks, run only with `--wasm-mods` (never part of the default bit-exact suite).
//!
//! Every guest is a real ABI v2 module built from text, packed as a `.citymod` archive in a temporary mods folder and
//! loaded through `Mods::load` in live timing, so a call crosses the same sites, encoder and `mod_call2` export as in
//! the game. The benchmarks are:
//!
//! - `unsubscribed_hook_fast_path`: `site::wants` plus an `edge_density` site no running mod listens to, with a wasm
//!   mod loaded: what every hot site pays while mods are on;
//! - `subscribed_abi2_call`: one `Month` round trip into a subscribed guest;
//! - `scalar_decide_fast_path`, `scalar_decide_subscribed_fold`, `scalar_decide_pure_memo_hit`: a decision site
//!   nobody subscribed to, a subscribed scalar fold, and a pure site answered from the memo;
//! - `synthetic_frame_all_official_mods`: one live frame with five guests on cold hooks only (lifecycle, `Month`,
//!   `SettingsChanged`): `frame`, `tick`, 16 `edge_density`, the vehicle, commute and traffic sites, and `Month` once
//!   every [`MONTH_EVERY`] frames. Its p50 is checked against the per-frame budget ([`DEFAULT_BUDGET_US`]);
//! - `tick_one_listener_of_{1,100}`, `edge_sweep_one_listener_of_{1,100}`, `edge_sweep_no_listener_of_100`: the
//!   plan's measurements, one `Tick` or `EdgeDensity` listener (zero-length replies, the capability its hook needs)
//!   with 0 or 99 idle guests loaded, and the no-listener control of the 64 x 64 x 16 sweep. Each iteration folds the
//!   calls it made against the calls it should have made.
//!
//! [`probe`] runs the same workloads round by round with the dispatch counters (subscribers visited, calls, bytes in
//! and out, loads settled), every guest's calls, cuts and overruns, and every round kept, aborted ones included
//! (`--wasm-mods-probe <PATH>` writes them as JSON).
//!
//! The sites and the decision handler are process-wide: each benchmark installs its own session (and handler) when
//! it is built, so the benchmarks run one at a time on the thread that built them.

use std::hint::black_box;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, Session};
use av_mods::{
    ChoiceStore, Choices, DispatchCounters, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline,
};
use avenue_mod_api::{
    CarInstance, CellRect, CellXZ, CommuteTripEvent, Date, Edge, EdgeDensityEvent, Flow, Hook, Money, MonthEvent,
    ObjRef, ReleaseReason, TickEvent, TrafficDrawEvent, TrafficFrameEvent, TripGoalCostEvent, VehicleDespawnEvent,
    VehicleId, VehiclePathEvent, VehicleReleaseEvent, VehicleSpawnEvent, ZoneType,
};
use framework::extension::decide::{self, Site};

use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};
use crate::json::Json;
use crate::report::Report;

/// The per-frame budget of every running mod together, in microseconds (0.05 ms).
pub const DEFAULT_BUDGET_US: f64 = 50.0;

/// The benchmark whose p50 the budget applies to.
pub const FRAME: &str = "wasm_mods/synthetic_frame_all_official_mods";

/// The synthetic frame sends `Month` once every this many frames (a month at Speed 3 and 60 fps, rounded).
pub const MONTH_EVERY: u64 = 1800;

/// Site calls per iteration of the micro-benchmarks: enough that the clock's resolution does not count.
const CALLS: u64 = 1024;

/// `edge_density` calls per synthetic frame: the 16 (from, to) pairs of one cell.
const EDGE_PAIRS: u8 = 16;

/// Seconds of one frame at 60 fps, and the sim step budget of one tick at Speed 3.
const FRAME_SECONDS: f32 = 1.0 / 60.0;
const STEP_BUDGET_MS: f32 = 8.0;

/// The ids of the five guests of the synthetic frame, standing in for the official mods.
const OFFICIAL_STAND_INS: [&str; 5] = ["bench_a", "bench_b", "bench_c", "bench_d", "bench_e"];

/// The cold hooks the stand-ins listen to: nothing that fires inside a frame except a rare `Month`.
const COLD_HOOKS: [Hook; 6] =
    [Hook::Month, Hook::SettingsChanged, Hook::CityOpened, Hook::CityClosed, Hook::CitySaving, Hook::PluginsLoaded];

/// Decision sites of the scalar benchmarks: one nobody subscribes to, one folded on every call, one pure.
const DECIDE_UNSUBSCRIBED: Site = Site::CursorType;
const DECIDE_FOLDED: Site = Site::AccidentProbability;
const DECIDE_PURE: Site = Site::GrowthSideBonus;

/// Every benchmark of the `--wasm-mods` run, in report order.
pub fn specs() -> Vec<BenchSpec> {
    vec![
        BenchSpec { name: "wasm_mods/unsubscribed_hook_fast_path", ops_per_iter: CALLS, build: unsubscribed_hook },
        BenchSpec { name: "wasm_mods/subscribed_abi2_call", ops_per_iter: 1, build: subscribed_call },
        BenchSpec { name: "wasm_mods/scalar_decide_fast_path", ops_per_iter: CALLS, build: decide_unsubscribed },
        BenchSpec { name: "wasm_mods/scalar_decide_subscribed_fold", ops_per_iter: CALLS, build: decide_folded },
        BenchSpec { name: "wasm_mods/scalar_decide_pure_memo_hit", ops_per_iter: CALLS, build: decide_memo_hit },
        BenchSpec { name: FRAME, ops_per_iter: 1, build: synthetic_frame },
        BenchSpec { name: "wasm_mods/tick_one_listener_of_1", ops_per_iter: 1, build: tick_of_1 },
        BenchSpec { name: "wasm_mods/tick_one_listener_of_100", ops_per_iter: 1, build: tick_of_100 },
        BenchSpec { name: "wasm_mods/edge_sweep_one_listener_of_1", ops_per_iter: SWEEP_CALLS, build: sweep_of_1 },
        BenchSpec { name: "wasm_mods/edge_sweep_one_listener_of_100", ops_per_iter: SWEEP_CALLS, build: sweep_of_100 },
        BenchSpec {
            name: "wasm_mods/edge_sweep_no_listener_of_100",
            ops_per_iter: SWEEP_CALLS,
            build: sweep_no_listener_of_100,
        },
    ]
}

/// `Ok` when the measured p50 is under the budget; a NaN or a p50 at or above the budget is an error.
pub fn check_budget(p50_us: f64, budget_us: f64) -> Result<(), String> {
    if p50_us < budget_us {
        Ok(())
    } else {
        Err(format!("{FRAME} p50 {p50_us:.3} us is not under the {budget_us:.3} us per-frame budget"))
    }
}

/// The p50 of the synthetic frame in `report`, in microseconds per frame; `None` when the report does not have it.
pub fn frame_p50_us(report: &Report) -> Option<f64> {
    let frame = report.benchmarks.iter().find(|m| m.name == FRAME)?;
    let per_frame_ns = frame.stats.p50 * u64_to_f64(frame.ops_per_iter.max(1));
    Some(per_frame_ns / 1000.0)
}

/// Removes every session and decision handler the benchmarks installed on this thread.
pub fn teardown() {
    drop(site::uninstall());
    decide::uninstall();
}

/// What `--wasm-mods` adds to the command line, taken out before the common options are parsed.
#[derive(Clone, Debug, PartialEq)]
pub struct WasmModsOptions {
    /// Run the WASM mod benchmarks instead of the default suite.
    pub enabled: bool,
    /// Fail the run when the synthetic frame's p50 is not under `budget_us`.
    pub check_budget: bool,
    pub budget_us: f64,
    /// Also run the plan's probes ([`plan_probes`]) and write every round, with each guest's calls, cuts and
    /// overruns, to this JSON file.
    pub probe: Option<std::path::PathBuf>,
}

impl Default for WasmModsOptions {
    fn default() -> Self {
        Self { enabled: false, check_budget: false, budget_us: DEFAULT_BUDGET_US, probe: None }
    }
}

pub const USAGE: &str = "\
WASM MOD OPTIONS (not part of the default bit-exact suite):
    --wasm-mods            Run the WASM mod runtime benchmarks instead of the default suite
    --check-budget         With --wasm-mods: exit with status 1 when the synthetic frame's p50 is not under the budget
    --budget-us <US>       With --wasm-mods: the per-frame budget in microseconds (default 50, i.e. 0.05 ms)
    --wasm-mods-probe <PATH>
                           With --wasm-mods: also run the 1 vs 100 guest probes (tick, edge sweep), every round
                           kept, and write them with each guest's calls, cuts and overruns to PATH as JSON
";

/// Splits `--wasm-mods`, `--check-budget`, `--budget-us <US>` and `--wasm-mods-probe <PATH>` from the other arguments, which are returned in
/// order for the common parser.
pub fn split_args(args: impl IntoIterator<Item = String>) -> Result<(WasmModsOptions, Vec<String>), String> {
    let mut options = WasmModsOptions::default();
    let mut budget_given = false;
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--wasm-mods" => options.enabled = true,
            "--check-budget" => options.check_budget = true,
            "--budget-us" => {
                let text = it.next().ok_or("--budget-us needs a value")?;
                options.budget_us = match text.parse::<f64>() {
                    Ok(v) if v.is_finite() && v > 0.0 => v,
                    _ => return Err(format!("--budget-us: {text:?} is not a positive number of microseconds")),
                };
                budget_given = true;
            }
            "--wasm-mods-probe" => {
                options.probe = Some(it.next().ok_or("--wasm-mods-probe needs a path")?.into());
            }
            _ => rest.push(arg),
        }
    }
    if !options.enabled && (options.check_budget || budget_given || options.probe.is_some()) {
        return Err("--check-budget, --budget-us and --wasm-mods-probe need --wasm-mods".into());
    }
    Ok((options, rest))
}

/// The game as the benchmarks' mods see it: an empty 64x64 city.
struct NullWorld;

impl WorldView for NullWorld {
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

/// What a benchmark guest answers to every call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    /// Nothing: a zero-length reply, the valid "no answer" of every hook.
    Empty,
    /// The same three bytes "OK!" from a fixed address. Not a valid answer of any hook that answers (a density reads
    /// it as a malformed `f32` and drops it); kept for the original benchmarks, whose checksums it fixes.
    Ok3,
}

/// One benchmark guest: its id, the hooks it listens to, the `capabilities` list of its manifest (TOML) and its
/// reply.
#[derive(Clone, Debug)]
struct GuestSpec {
    id: String,
    hooks: Vec<Hook>,
    capabilities: &'static str,
    reply: Reply,
}

impl GuestSpec {
    /// A guest of the original benchmarks: no capability, the three-byte reply.
    fn original(id: &str, hooks: &[Hook]) -> GuestSpec {
        GuestSpec { id: id.to_owned(), hooks: hooks.to_vec(), capabilities: "[]", reply: Reply::Ok3 }
    }
}

/// An ABI v2 guest listening to `hooks`: every call answers `reply` with no allocation, so a benchmark measures the
/// host's side of the crossing.
fn guest_text(hooks: &[Hook], reply: Reply) -> String {
    let subscribe: String = hooks.iter().map(|h| format!(" (call $subscribe (i32.const {}))", h.wire_id())).collect();
    let answer = match reply {
        Reply::Empty => "(i64.const 0)",
        Reply::Ok3 => "(i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const 3))",
    };
    format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 2048) "OK!")
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_abi") (result i32) (i32.const 2))
  (func (export "mod_inbox") (result i64) (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const 1024)))
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_register"){subscribe})
  (func (export "mod_call2") (param i32 i32) (result i64) {answer})
  (func (export "mod_call") (param i32 i32 i32) (result i64) {answer})
  (func (export "mod_job") (param i32 i32 i32)))"#
    )
}

/// Packs one guest per `(id, hooks)` into `<dir>/mods`, turns them all on in `<dir>/settings` and loads them in live
/// timing. Panics with the loader's problems when a guest does not run: a benchmark of a refused mod measures nothing.
///
/// In live timing a guest's start (instantiation and `mod_register`) runs under the wall-clock call deadline. On a
/// starved machine, such as a shared CI runner with every test thread on a few cores, the scheduler can park the
/// thread past it and the start is cut although the guest is healthy. The load is then tried again, up to
/// [`LOAD_ATTEMPTS`] times; a guest that still does not run is a real failure.
fn load_guests(dir: &Path, guests: &[GuestSpec]) -> Mods {
    let mut mods = load_guests_once(dir, guests);
    for _ in 1..LOAD_ATTEMPTS {
        if guests.iter().all(|guest| mods.is_running(&guest.id)) {
            break;
        }
        drop(mods);
        mods = load_guests_once(dir, guests);
    }
    for GuestSpec { id, hooks, .. } in guests {
        assert!(mods.is_running(id), "the guest {id} does not run: {:?}", mods.problems());
        for &hook in hooks {
            assert!(mods.wants(hook), "the guest {id} does not listen to {hook:?}: {:?}", mods.problems());
        }
    }
    mods
}

/// How many times [`load_guests`] loads the guests before a guest that does not run fails the benchmark.
const LOAD_ATTEMPTS: usize = 3;

/// One load of the guests (see [`load_guests`]).
fn load_guests_once(dir: &Path, guests: &[GuestSpec]) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the mods folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the settings folder is made");
    let mut choices = Choices::default();
    for GuestSpec { id, hooks, capabilities, reply } in guests {
        let code = wat::parse_str(guest_text(hooks, *reply)).expect("the guest text is valid");
        let manifest = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
             capabilities = {capabilities}\n"
        );
        let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}")))
            .expect("the package is created");
        let mut zip = zip::ZipWriter::new(file);
        for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
            zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("a package entry starts");
            zip.write_all(bytes).expect("a package entry is written");
        }
        zip.finish().expect("the package is finished");
        choices.set_enabled(ModId::new(id.as_str()).expect("a valid mod id"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("the choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "bench".to_owned(),
        timing: Timing::Play,
        spawn: run_inline(),
    })
}

/// Installs a session running `guests` on this thread (replacing any earlier one); the folder must outlive it.
fn install_guests(guests: &[(&str, &[Hook])]) -> tempfile::TempDir {
    let specs: Vec<GuestSpec> = guests.iter().map(|&(id, hooks)| GuestSpec::original(id, hooks)).collect();
    install_specs(&specs)
}

/// [`install_guests`] for guests described in full.
fn install_specs(guests: &[GuestSpec]) -> tempfile::TempDir {
    drop(site::uninstall());
    let dir = tempfile::Builder::new().prefix("av-bench-wasm-mods-").tempdir().expect("a temporary folder");
    let mods = load_guests(dir.path(), guests);
    site::install(Session { mods, world: Box::new(NullWorld) });
    assert!(site::active(), "the guests run");
    dir
}

fn density_event(pair: u8) -> EdgeDensityEvent {
    const EDGES: [Edge; 4] = [Edge::West, Edge::North, Edge::East, Edge::South];
    EdgeDensityEvent {
        cell: CellXZ { x: 1, z: 1 },
        from: EDGES[usize::from(pair / 4) % 4],
        to: EDGES[usize::from(pair % 4)],
        travel: 0,
        both: false,
    }
}

/// Folds a site's optional `f32` answer: its bits, or a marker for no answer.
fn fold_answer(hash: u64, answer: Option<f32>) -> u64 {
    fold(hash, answer.map_or(u64::MAX, |v| u64::from(v.to_bits())))
}

fn unsubscribed_hook() -> Iteration {
    let dir = install_guests(&[("bench_month", &[Hook::Month])]);
    Box::new(move || {
        let _folder = &dir;
        // Counted with one add per call and folded once, so the checksum costs less than the path it measures.
        let (mut wanted, mut answered) = (0u64, 0u64);
        for i in 0..CALLS {
            wanted += u64::from(site::wants(black_box(Hook::EdgeDensity)));
            let answer = site::edge_density(|| density_event(u8::try_from(i % 16).unwrap_or(0)));
            answered += u64::from(black_box(answer).is_some());
        }
        fold(fold(FOLD_SEED, wanted), answered)
    })
}

fn subscribed_call() -> Iteration {
    let dir = install_guests(&[("bench_month", &[Hook::Month])]);
    Box::new(move || {
        let _folder = &dir;
        site::month(|| MonthEvent { date: black_box(Date::default()) });
        fold(FOLD_SEED, u64::from(site::wants(Hook::Month)))
    })
}

/// How many times [`folding_handler`] ran: a pure-memo hit must not add to it, a folded call must.
static HANDLER_CALLS: AtomicU32 = AtomicU32::new(0);

/// The decision handler of the scalar benchmarks: a fold that depends on the site, the arguments and `current`.
fn folding_handler(site: Site, args: [i64; 4], current: i64) -> i64 {
    HANDLER_CALLS.fetch_add(1, Ordering::Relaxed);
    current.wrapping_add(args[0]) ^ i64::from(site.id())
}

fn install_decider() {
    decide::install(folding_handler, DECIDE_FOLDED.bit() | DECIDE_PURE.bit(), DECIDE_PURE.bit());
}

/// One iteration of [`CALLS`] decisions at `site`; `vary` gives each call different arguments.
fn decide_loop(site: Site, vary: bool) -> Iteration {
    install_decider();
    Box::new(move || {
        // Summed with one add per call and folded once, so the checksum costs less than the path it measures.
        let mut sum = 0u64;
        for i in 0..CALLS {
            let arg = if vary { i64::try_from(i).unwrap_or(0) } else { 7 };
            let answer = decide::decide(black_box(site), black_box([arg, 0, 0, 0]), black_box(1));
            sum = sum.wrapping_add(answer.cast_unsigned());
        }
        fold(FOLD_SEED, sum)
    })
}

fn decide_unsubscribed() -> Iteration {
    decide_loop(DECIDE_UNSUBSCRIBED, true)
}

fn decide_folded() -> Iteration {
    decide_loop(DECIDE_FOLDED, true)
}

fn decide_memo_hit() -> Iteration {
    decide_loop(DECIDE_PURE, false)
}

fn synthetic_frame() -> Iteration {
    let guests: Vec<(&str, &[Hook])> = OFFICIAL_STAND_INS.iter().map(|&id| (id, &COLD_HOOKS[..])).collect();
    let dir = install_guests(&guests);
    let mut frame: u64 = 0;
    let mut cars: Vec<CarInstance> = Vec::new();
    Box::new(move || {
        let _folder = &dir;
        frame += 1;
        site::frame(FRAME_SECONDS);
        site::tick(|| TickEvent { date: Date::default(), speed: 3 }, STEP_BUDGET_MS);
        if frame.is_multiple_of(MONTH_EVERY) {
            site::month(|| MonthEvent { date: Date::default() });
        }
        let mut hash = FOLD_SEED;
        for pair in 0..EDGE_PAIRS {
            hash = fold_answer(hash, site::edge_density(|| density_event(pair)));
        }
        let cell = CellXZ { x: 1, z: 1 };
        let vehicle = VehicleId(1);
        let spawn = site::vehicle_spawn(|| VehicleSpawnEvent {
            cell,
            layer: 0,
            path_type: 1,
            edge: Edge::West,
            lane: 0,
            density: 0.0,
        });
        hash = fold(hash, u64::from(spawn == Flow::Cancel));
        let path = site::vehicle_path(|| VehiclePathEvent { vehicle, cell, path_type: 1, entry: Edge::West, key: 0 });
        hash = fold(hash, path.map_or(u64::MAX, u64::from));
        let kept = site::vehicle_keep_alive(|| VehicleReleaseEvent {
            vehicle,
            cell,
            layer: 0,
            path_type: 1,
            reason: ReleaseReason::Offscreen,
        });
        hash = fold(hash, u64::from(kept));
        site::vehicle_despawn(|| VehicleDespawnEvent { vehicle, cell, path_type: 1, immediate: false });
        site::commute_trip(|| CommuteTripEvent {
            origin: cell,
            destination: cell,
            found: false,
            route: Vec::new(),
            modes: Vec::new(),
            commuters: 1,
            cost: 0.0,
        });
        let cost = site::trip_goal_cost(|| TripGoalCostEvent {
            origin: cell,
            destination: cell,
            route: Vec::new(),
            modes: Vec::new(),
            commuters: 1,
            cost: 0.0,
        });
        hash = fold_answer(hash, cost);
        let view = CellRect { x0: 0, z0: 0, x1: 63, z1: 63 };
        cars.clear();
        site::traffic_frame(|| TrafficFrameEvent { seconds: FRAME_SECONDS, view }, &mut cars);
        site::traffic_draw(|| TrafficDrawEvent { view }, &mut cars);
        fold(hash, u64::try_from(cars.len()).unwrap_or(u64::MAX))
    })
}

/// The side of the square city a sweep covers, in cells.
const SWEEP_SIDE: i32 = 64;

/// `edge_density` calls per sweep: every cell of a 64 x 64 city, each with its 16 (from, to) pairs.
pub const SWEEP_CALLS: u64 = 64 * 64 * 16;

/// The guest that listens in the one-listener workloads; its id sorts after every idle guest's, so it is last in
/// load order (the worst place for a walk over the whole order).
pub const LISTENER: &str = "zz_listener";

/// What a probe or a one-listener benchmark drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
    /// `site::tick` with one guest listening to `Tick`.
    Tick,
    /// A full sweep of `site::edge_density` with one guest listening to `EdgeDensity` (and declining).
    EdgeSweep,
    /// The same sweep with no guest listening: every loaded guest is idle.
    EdgeSweepNoListener,
}

impl Workload {
    fn name(self) -> &'static str {
        match self {
            Workload::Tick => "tick",
            Workload::EdgeSweep => "edge_sweep",
            Workload::EdgeSweepNoListener => "edge_sweep_no_listener",
        }
    }

    /// Calls the listener must get per unit of the workload (one tick, one sweep).
    fn calls_per_unit(self) -> u64 {
        match self {
            Workload::Tick => 1,
            Workload::EdgeSweep => SWEEP_CALLS,
            Workload::EdgeSweepNoListener => 0,
        }
    }
}

/// `loaded` guests for `workload`: idle guests (`Month` only) and, unless no one listens, the listener last. Every
/// guest answers with a zero-length reply; the density listener has the `traffic` capability its hook needs.
fn workload_guests(loaded: usize, workload: Workload) -> Vec<GuestSpec> {
    let listener = match workload {
        Workload::Tick => Some(GuestSpec {
            id: LISTENER.to_owned(),
            hooks: vec![Hook::Tick],
            capabilities: "[]",
            reply: Reply::Empty,
        }),
        Workload::EdgeSweep => Some(GuestSpec {
            id: LISTENER.to_owned(),
            hooks: vec![Hook::EdgeDensity],
            capabilities: "[\"traffic\"]",
            reply: Reply::Empty,
        }),
        Workload::EdgeSweepNoListener => None,
    };
    let idle = loaded - usize::from(listener.is_some());
    let mut guests: Vec<GuestSpec> = (0..idle)
        .map(|n| GuestSpec {
            id: format!("idle_{n:03}"),
            hooks: vec![Hook::Month],
            capabilities: "[]",
            reply: Reply::Empty,
        })
        .collect();
    guests.extend(listener);
    guests
}

/// One unit of `workload`: one tick, or one sweep. Returns how many density answers came back.
fn run_unit(workload: Workload, step_budget_ms: f32) -> u64 {
    match workload {
        Workload::Tick => {
            site::tick(|| TickEvent { date: Date::default(), speed: 3 }, step_budget_ms);
            0
        }
        Workload::EdgeSweep | Workload::EdgeSweepNoListener => sweep(),
    }
}

/// One `edge_density` call for every cell and pair of the 64 x 64 city; the number of answers.
fn sweep() -> u64 {
    const EDGES: [Edge; 4] = [Edge::West, Edge::North, Edge::East, Edge::South];
    let mut answered = 0u64;
    for x in 0..SWEEP_SIDE {
        for z in 0..SWEEP_SIDE {
            for pair in 0..EDGE_PAIRS {
                let answer = site::edge_density(|| EdgeDensityEvent {
                    cell: CellXZ { x, z },
                    from: EDGES[usize::from(pair / 4)],
                    to: EDGES[usize::from(pair % 4)],
                    travel: 1,
                    both: false,
                });
                answered += u64::from(black_box(answer).is_some());
            }
        }
    }
    answered
}

/// The installed session's dispatch counters.
fn counters() -> DispatchCounters {
    site::with_mods(|mods| mods.dispatch_counters()).unwrap_or_default()
}

/// A benchmark of `workload` with `loaded` guests. Each iteration folds the calls it made and the calls it should
/// have made, so a throttled, cut or switched-off listener makes the measurement non-repeatable in the report
/// instead of quietly cheaper.
fn one_listener(loaded: usize, workload: Workload) -> Iteration {
    let dir = install_specs(&workload_guests(loaded, workload));
    let mut last = counters().calls;
    Box::new(move || {
        let _folder = &dir;
        let answered = run_unit(workload, STEP_BUDGET_MS);
        let now = counters().calls;
        let made = now - last;
        last = now;
        fold(fold(fold(FOLD_SEED, made), workload.calls_per_unit()), answered)
    })
}

fn tick_of_1() -> Iteration {
    one_listener(1, Workload::Tick)
}

fn tick_of_100() -> Iteration {
    one_listener(100, Workload::Tick)
}

fn sweep_of_1() -> Iteration {
    one_listener(1, Workload::EdgeSweep)
}

fn sweep_of_100() -> Iteration {
    one_listener(100, Workload::EdgeSweep)
}

fn sweep_no_listener_of_100() -> Iteration {
    one_listener(100, Workload::EdgeSweepNoListener)
}

/// One probe: how many guests, which workload, how many units are run before timing and how many are timed, and the
/// step budget each tick is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeConfig {
    pub loaded: usize,
    pub workload: Workload,
    pub warmup: u32,
    pub measured: u32,
    pub step_budget_ms: f32,
}

impl ProbeConfig {
    /// The plan's measurement: 200 warmup ticks and 10,000 timed ones, or one warmup sweep and 100 timed ones, with
    /// an 8 ms step.
    pub fn plan(loaded: usize, workload: Workload) -> ProbeConfig {
        let (warmup, measured) = if workload == Workload::Tick { (200, 10_000) } else { (1, 100) };
        ProbeConfig { loaded, workload, warmup, measured, step_budget_ms: STEP_BUDGET_MS }
    }
}

/// What one guest went through in a round, counted from its load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestOutcome {
    pub id: String,
    pub calls: u64,
    pub cuts: u32,
    pub overruns: u32,
    pub running: bool,
}

/// One round of a probe: every timed unit in nanoseconds, in order, the listener's expected calls since the load,
/// what the dispatch counted over the timed units, the calls the listener missed and every guest's outcome. A
/// round with a missed call, a cut, a guest called that should not be or a guest no longer running is `aborted`,
/// naming the first offending guest; it is kept all the same.
#[derive(Clone, Debug)]
pub struct ProbeRound {
    pub samples_ns: Vec<u64>,
    pub expected_calls: u64,
    pub counters: DispatchCounters,
    pub missed: u64,
    pub guests: Vec<GuestOutcome>,
    pub aborted: Option<String>,
}

impl ProbeRound {
    /// The nearest-rank percentile `p` (0 to 100) of the timed units, in nanoseconds; 0 with no sample.
    pub fn percentile_ns(&self, p: f64) -> u64 {
        let mut sorted = self.samples_ns.clone();
        sorted.sort_unstable();
        let Some(last) = sorted.len().checked_sub(1) else { return 0 };
        let rank = (p / 100.0 * u64_to_f64(sorted.len() as u64)).ceil();
        // The rank is between 0 and the sample count, so it fits.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let at = (rank as usize).saturating_sub(1).min(last);
        sorted[at]
    }
}

/// The calls the listener missed and why the round is not clean, if it is not: the first guest that stopped
/// running, was cut, was called although idle, or (the listener) missed calls. `expected` is the listener's.
pub fn round_outcome(expected: u64, listener: Option<&str>, guests: &[GuestOutcome]) -> (u64, Option<String>) {
    let mut missed = 0;
    let mut aborted = None;
    for guest in guests {
        let is_listener = listener == Some(guest.id.as_str());
        let want = if is_listener { expected } else { 0 };
        if is_listener {
            missed = want.saturating_sub(guest.calls);
        }
        let why = if !guest.running {
            Some(format!("{} stopped running", guest.id))
        } else if guest.cuts > 0 {
            Some(format!("{} had {} cut calls", guest.id, guest.cuts))
        } else if guest.calls != want {
            Some(format!("{} made {} calls of {want} expected ({} overruns)", guest.id, guest.calls, guest.overruns))
        } else {
            None
        };
        if aborted.is_none() {
            aborted = why;
        }
    }
    (missed, aborted)
}

/// Runs `rounds` rounds of `config`, each on a fresh load, and returns every one of them in order, aborted ones
/// included: no round is dropped and none is picked as the best.
pub fn probe(config: &ProbeConfig, rounds: u32) -> Vec<ProbeRound> {
    let guests = workload_guests(config.loaded, config.workload);
    let listener = (config.workload != Workload::EdgeSweepNoListener).then_some(LISTENER);
    let mut out = Vec::new();
    for _ in 0..rounds {
        let dir = install_specs(&guests);
        for _ in 0..config.warmup {
            run_unit(config.workload, config.step_budget_ms);
        }
        site::with_mods(Mods::reset_dispatch_counters);
        let mut samples_ns = Vec::with_capacity(config.measured as usize);
        for _ in 0..config.measured {
            let start = Instant::now();
            black_box(run_unit(config.workload, config.step_budget_ms));
            samples_ns.push(u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX));
        }
        let counters = counters();
        let outcomes: Vec<GuestOutcome> = site::with_mods(|mods| {
            guests
                .iter()
                .map(|guest| {
                    let stats = mods.stats(&guest.id).unwrap_or_default();
                    GuestOutcome {
                        id: guest.id.clone(),
                        calls: stats.calls,
                        cuts: stats.cuts,
                        overruns: stats.overruns,
                        running: mods.is_running(&guest.id),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
        let expected_calls = u64::from(config.warmup + config.measured) * config.workload.calls_per_unit();
        let (missed, aborted) = round_outcome(expected_calls, listener, &outcomes);
        out.push(ProbeRound { samples_ns, expected_calls, counters, missed, guests: outcomes, aborted });
        drop(site::uninstall());
        drop(dir);
    }
    out
}

/// The rounds the `--wasm-mods-probe` report runs of each probe.
pub const PROBE_ROUNDS: u32 = 5;

/// The probes of the `--wasm-mods-probe` report: the plan's two measurements, 1 against 100 loaded guests.
pub fn plan_probes() -> Vec<ProbeConfig> {
    vec![
        ProbeConfig::plan(1, Workload::Tick),
        ProbeConfig::plan(100, Workload::Tick),
        ProbeConfig::plan(1, Workload::EdgeSweep),
        ProbeConfig::plan(100, Workload::EdgeSweep),
        ProbeConfig::plan(100, Workload::EdgeSweepNoListener),
    ]
}

fn num(v: u64) -> Json {
    Json::Num(u64_to_f64(v))
}

/// One probe and all its rounds as JSON: per round the p50, p95 and p99 of the timed units, the counts, and every
/// guest that was cut, overran, stopped or made other than its expected calls (idle guests that behaved are
/// summed, not listed).
pub fn probe_json(config: &ProbeConfig, rounds: &[ProbeRound]) -> Json {
    let rounds = rounds
        .iter()
        .map(|round| {
            let c = round.counters;
            let listener = (config.workload != Workload::EdgeSweepNoListener).then_some(LISTENER);
            let notable: Vec<Json> = round
                .guests
                .iter()
                .filter(|g| {
                    listener == Some(g.id.as_str()) || g.cuts > 0 || g.overruns > 0 || !g.running || g.calls > 0
                })
                .map(|g| {
                    Json::Obj(vec![
                        ("id".into(), Json::Str(g.id.clone())),
                        ("calls".into(), num(g.calls)),
                        ("cuts".into(), num(u64::from(g.cuts))),
                        ("overruns".into(), num(u64::from(g.overruns))),
                        ("running".into(), Json::Bool(g.running)),
                    ])
                })
                .collect();
            Json::Obj(vec![
                ("p50_ns".into(), num(round.percentile_ns(50.0))),
                ("p95_ns".into(), num(round.percentile_ns(95.0))),
                ("p99_ns".into(), num(round.percentile_ns(99.0))),
                ("samples".into(), num(round.samples_ns.len() as u64)),
                ("expected_calls".into(), num(round.expected_calls)),
                ("missed".into(), num(round.missed)),
                ("visited".into(), num(c.visited)),
                ("calls".into(), num(c.calls)),
                ("bytes_in".into(), num(c.bytes_in)),
                ("bytes_out".into(), num(c.bytes_out)),
                ("settled".into(), num(c.settled)),
                ("aborted".into(), round.aborted.clone().map_or(Json::Null, Json::Str)),
                ("guests".into(), Json::Arr(notable)),
            ])
        })
        .collect();
    Json::Obj(vec![
        ("workload".into(), Json::Str(config.workload.name().into())),
        ("loaded".into(), num(config.loaded as u64)),
        ("warmup".into(), num(u64::from(config.warmup))),
        ("measured".into(), num(u64::from(config.measured))),
        ("step_budget_ms".into(), Json::Num(f64::from(config.step_budget_ms))),
        ("rounds".into(), Json::Arr(rounds)),
    ])
}

/// Runs [`plan_probes`], [`PROBE_ROUNDS`] rounds each, and writes their JSON to `path`.
pub fn write_probe(path: &Path) -> Result<(), String> {
    let probes = plan_probes()
        .iter()
        .map(|config| {
            eprintln!("probe {} of {}", config.workload.name(), config.loaded);
            probe_json(config, &probe(config, PROBE_ROUNDS))
        })
        .collect();
    let report = Json::Obj(vec![
        ("profile".into(), Json::Str(if cfg!(debug_assertions) { "debug" } else { "release" }.into())),
        ("probes".into(), Json::Arr(probes)),
    ]);
    std::fs::write(path, report.to_pretty() + "\n").map_err(|e| format!("cannot write {}: {e}", path.display()))
}

// Operation counts stay far below 2^52, where the conversion to f64 is exact.
#[allow(clippy::cast_precision_loss)]
fn u64_to_f64(v: u64) -> f64 {
    v as f64
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use super::*;
    use crate::harness::{Config, Measurement, Stats};

    /// The sites, the decision handler and their flags are process-wide: these tests take turns.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn calls_of(id: &str) -> u64 {
        site::with_mods(|mods| mods.stats(id).map(|s| s.calls)).flatten().expect("the guest is loaded")
    }

    /// Behaviour: the `--wasm-mods` suite has its eleven benchmarks, all under `wasm_mods/`, with unique names.
    /// Why: the budget check finds the frame by name, and the report compares by name.
    #[test]
    fn the_suite_has_the_named_benchmarks() {
        let names: Vec<&str> = specs().iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "wasm_mods/unsubscribed_hook_fast_path",
                "wasm_mods/subscribed_abi2_call",
                "wasm_mods/scalar_decide_fast_path",
                "wasm_mods/scalar_decide_subscribed_fold",
                "wasm_mods/scalar_decide_pure_memo_hit",
                FRAME,
                "wasm_mods/tick_one_listener_of_1",
                "wasm_mods/tick_one_listener_of_100",
                "wasm_mods/edge_sweep_one_listener_of_1",
                "wasm_mods/edge_sweep_one_listener_of_100",
                "wasm_mods/edge_sweep_no_listener_of_100",
            ]
        );
        assert!(specs().iter().all(|s| s.ops_per_iter > 0));
    }

    /// Behaviour: every benchmark returns the same checksum on every iteration, and a teardown leaves no mod active.
    /// Why: the harness flags a workload whose checksum moves as not comparable.
    #[test]
    fn every_benchmark_is_repeatable() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        for spec in specs() {
            let mut run = (spec.build)();
            let first = run();
            for _ in 0..3 {
                assert_eq!(run(), first, "{} changed its checksum", spec.name);
            }
        }
        teardown();
        assert!(!site::active());
        assert!(!decide::has_subscriber(DECIDE_FOLDED));
    }

    /// Behaviour: an unsubscribed site with a wasm mod loaded never calls the guest, and builds no event.
    /// Why: the fast path must stay one load and a branch, never a crossing.
    #[test]
    fn the_unsubscribed_fast_path_never_reaches_the_guest() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let mut run = unsubscribed_hook();
        assert!(site::active() && site::wants(Hook::Month) && !site::wants(Hook::EdgeDensity));
        let before = calls_of("bench_month");
        run();
        assert_eq!(calls_of("bench_month"), before);
        assert_eq!(site::edge_density(|| unreachable!("no event is built for an unsubscribed hook")), None);
        teardown();
    }

    /// Behaviour: each iteration of the subscribed benchmark is one real call into the guest, never cut.
    /// Why: a refused or cut guest would make the round trip look free.
    #[test]
    fn the_subscribed_call_crosses_into_the_guest_every_iteration() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let mut run = subscribed_call();
        let before = calls_of("bench_month");
        for _ in 0..10 {
            run();
        }
        assert_eq!(calls_of("bench_month"), before + 10);
        let cuts = site::with_mods(|mods| mods.stats("bench_month").map(|s| s.cuts)).flatten();
        assert_eq!(cuts, Some(0));
        teardown();
    }

    /// Behaviour: the three decision benchmarks hit what they name: the game's value with no subscriber, the
    /// handler's fold when subscribed, and the same answer again from the pure memo.
    #[test]
    fn the_decision_benchmarks_take_their_paths() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        install_decider();
        assert!(!decide::has_subscriber(DECIDE_UNSUBSCRIBED));
        assert_eq!(decide::decide(DECIDE_UNSUBSCRIBED, [5, 0, 0, 0], 1), 1);
        assert_eq!(decide::decide(DECIDE_FOLDED, [5, 0, 0, 0], 1), folding_handler(DECIDE_FOLDED, [5, 0, 0, 0], 1));
        let pure = folding_handler(DECIDE_PURE, [7, 0, 0, 0], 1);
        assert_ne!(pure, 1, "the fold changes the answer, so a skipped handler would show");
        assert_eq!(decide::decide(DECIDE_PURE, [7, 0, 0, 0], 1), pure);
        assert_eq!(decide::decide(DECIDE_PURE, [7, 0, 0, 0], 1), pure);
        teardown();
    }

    /// Behaviour: two identical calls at a pure site run the handler once (the second is a memo hit), and two
    /// identical calls at a folded site run it twice.
    /// Why: without the counter a memo that never caches would still return the right answers and the benchmark
    /// would silently measure the handler instead of the memo.
    #[test]
    fn the_pure_memo_skips_the_handler_and_the_fold_does_not() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        install_decider();
        HANDLER_CALLS.store(0, Ordering::Relaxed);
        let first = decide::decide(DECIDE_PURE, [9, 0, 0, 0], 1);
        let second = decide::decide(DECIDE_PURE, [9, 0, 0, 0], 1);
        assert_eq!(first, second);
        assert_eq!(HANDLER_CALLS.load(Ordering::Relaxed), 1, "the second pure call is a memo hit");
        HANDLER_CALLS.store(0, Ordering::Relaxed);
        let _ = decide::decide(DECIDE_FOLDED, [9, 0, 0, 0], 1);
        let _ = decide::decide(DECIDE_FOLDED, [9, 0, 0, 0], 1);
        assert_eq!(HANDLER_CALLS.load(Ordering::Relaxed), 2, "a folded site runs the handler every call");
        teardown();
    }

    /// Rounds of ordinary frames [`the_synthetic_frame_is_cold_and_under_budget`] may time before its p50 must be
    /// under the budget.
    const BUDGET_ROUNDS: u64 = 3;

    /// Behaviour: the synthetic frame loads the five stand-ins on cold hooks only, makes no crossing in an ordinary
    /// frame, sends `Month` to all five once every `MONTH_EVERY` frames, and its steady-state p50 is under the
    /// 0.05 ms budget. Why: this is the per-frame cost the official mods may add.
    /// The p50 is the best of up to [`BUDGET_ROUNDS`] rounds of `MONTH_EVERY` frames: other work on the machine (the
    /// other tests, a shared CI runner) only ever adds time, so a frame that fits the budget in one round fits it.
    #[test]
    fn the_synthetic_frame_is_cold_and_under_budget() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let mut run = synthetic_frame();
        for id in OFFICIAL_STAND_INS {
            assert_eq!(calls_of(id), 0, "{id} was called before any frame");
        }
        for hook in [Hook::EdgeDensity, Hook::Tick, Hook::TrafficFrame, Hook::VehicleSpawn, Hook::CameraInput] {
            assert!(!site::wants(hook), "a stand-in listens to the hot hook {hook:?}");
        }
        let mut best = f64::INFINITY;
        for round in 1..=BUDGET_ROUNDS {
            let mut samples = Vec::new();
            for _ in 1..MONTH_EVERY {
                let start = Instant::now();
                black_box(run());
                samples.push(start.elapsed().as_secs_f64() * 1e6);
            }
            for id in OFFICIAL_STAND_INS {
                assert_eq!(calls_of(id), round - 1, "{id} was called in an ordinary frame");
            }
            run();
            for id in OFFICIAL_STAND_INS {
                assert_eq!(calls_of(id), round, "{id} missed the month");
            }
            best = best.min(Stats::from_samples(&mut samples).p50);
            if check_budget(best, DEFAULT_BUDGET_US).is_ok() {
                break;
            }
        }
        assert!(check_budget(best, DEFAULT_BUDGET_US).is_ok(), "synthetic frame p50 {best:.3} us");
        teardown();
    }

    fn encoded_len(event: &impl avenue_mod_api::Wire) -> u64 {
        let mut bytes = Vec::new();
        event.encode(&mut bytes);
        bytes.len() as u64
    }

    /// A probe of `workload` whose step budget is too large for throttling to fire.
    fn unthrottled(loaded: usize, workload: Workload, measured: u32) -> ProbeConfig {
        ProbeConfig { loaded, workload, warmup: 0, measured, step_budget_ms: 1.0e9 }
    }

    /// Behaviour: 50 ticks with one `Tick` listener among 100 guests make exactly 50 calls, all into the listener,
    /// carry 50 encoded tick events in and nothing out (a zero-length reply), and visit one subscriber per tick; the
    /// bytes in are the same with 1 guest loaded; the budget settlement visits only the listener. Why: the counts are
    /// what the timings are read against; a walk over idle guests (the dispatch or the settlement), a three-byte reply
    /// or bytes charged to guests that were not called would each show here.
    #[test]
    fn one_tick_listener_among_100_reports_exact_calls_bytes_and_visits() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let rounds = probe(&unthrottled(100, Workload::Tick, 50), 1);
        let [round] = &rounds[..] else { panic!("one round: {rounds:?}") };
        let tick = encoded_len(&TickEvent { date: Date::default(), speed: 3 });
        assert_eq!(round.aborted, None);
        assert_eq!((round.expected_calls, round.missed), (50, 0));
        assert_eq!(round.guests.len(), 100);
        for guest in &round.guests {
            let want = if guest.id == LISTENER { 50 } else { 0 };
            assert_eq!((guest.calls, guest.cuts, guest.running), (want, 0, true), "{guest:?}");
        }
        let c = round.counters;
        assert_eq!((c.calls, c.bytes_in, c.bytes_out), (50, 50 * tick, 0), "{c:?}");
        assert_eq!(c.visited, 50, "one subscriber visited per tick: {c:?}");
        // Each tick's settlement settles the previous tick's call: the listener, once per tick after the first.
        assert_eq!(c.settled, 49, "only the listener, charged by its call, is settled: {c:?}");
        assert_eq!(round.samples_ns.len(), 50);
        let alone = probe(&unthrottled(1, Workload::Tick, 50), 1);
        assert_eq!(alone[0].counters, c, "idle guests add no bytes, calls or visits");
        teardown();
    }

    /// Behaviour: one sweep with the density listener among 100 guests makes 65,536 calls, each one 12-byte event
    /// in and a zero-length decline out, and visits only the listener. Why: the listener keeps its subscription only
    /// with the `traffic` capability, and a decline must be a valid empty reply, not a malformed answer.
    #[test]
    fn an_edge_sweep_counts_65536_declines_from_one_listener() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let rounds = probe(&unthrottled(100, Workload::EdgeSweep, 1), 1);
        let round = &rounds[0];
        assert_eq!(round.aborted, None);
        assert_eq!((round.expected_calls, round.missed), (SWEEP_CALLS, 0));
        let event =
            EdgeDensityEvent { cell: CellXZ { x: 0, z: 0 }, from: Edge::West, to: Edge::East, travel: 1, both: false };
        assert_eq!(encoded_len(&event), 12);
        let c = round.counters;
        assert_eq!((c.calls, c.bytes_in, c.bytes_out, c.visited), (SWEEP_CALLS, SWEEP_CALLS * 12, 0, SWEEP_CALLS));
        teardown();
    }

    /// Behaviour: the sweep with no listener never enters the runtime: no call, no visit. Why: the control row of
    /// the plan measures the site's fast path, not the dispatch.
    #[test]
    fn the_no_listener_control_never_crosses() {
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let rounds = probe(&unthrottled(100, Workload::EdgeSweepNoListener, 1), 1);
        let round = &rounds[0];
        assert_eq!(round.aborted, None);
        assert_eq!(round.counters, DispatchCounters::default());
        assert!(round.guests.iter().all(|g| g.calls == 0 && g.running));
        teardown();
    }

    /// Behaviour: a round where the listener made fewer calls than expected counts the missed ones and is marked
    /// aborted, naming the guest; every round of a probe is returned, in order. Why: the plan's runs that stopped on
    /// a throttled guest must show up, not be dropped for the best run.
    #[test]
    fn a_round_with_a_missed_step_is_kept_and_marked_aborted() {
        let guest =
            |id: &str, calls, overruns| GuestOutcome { id: id.to_owned(), calls, cuts: 0, overruns, running: true };
        let (missed, aborted) =
            round_outcome(10_200, Some(LISTENER), &[guest("idle_000", 0, 0), guest(LISTENER, 10_100, 1)]);
        assert_eq!(missed, 100);
        let why = aborted.expect("a missed call aborts the round");
        assert!(why.contains(LISTENER) && why.contains("10100") && why.contains("1 overruns"), "{why}");
        assert_eq!(round_outcome(10_200, Some(LISTENER), &[guest(LISTENER, 10_200, 0)]), (0, None));
        let (_, idle) = round_outcome(5, Some(LISTENER), &[guest("idle_007", 1, 0), guest(LISTENER, 5, 0)]);
        assert!(idle.is_some_and(|why| why.contains("idle_007")), "an idle guest that was called aborts the round");

        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let rounds = probe(&unthrottled(1, Workload::Tick, 5), 3);
        assert_eq!(rounds.len(), 3);
        assert!(rounds.iter().all(|r| r.samples_ns.len() == 5 && r.expected_calls == 5));
        let json = probe_json(&unthrottled(1, Workload::Tick, 5), &rounds);
        assert_eq!(json.get("rounds").and_then(Json::as_array).map(<[Json]>::len), Some(3));
        let first = &json.get("rounds").and_then(Json::as_array).expect("rounds")[0];
        let guests = first.get("guests").and_then(Json::as_array).expect("guests");
        assert_eq!(guests[0].get("id").and_then(Json::as_str), Some(LISTENER));
        assert_eq!(guests[0].get("cuts").and_then(Json::as_f64), Some(0.0));
        teardown();
    }

    /// Behaviour: the percentiles are nearest-rank over the samples of one round.
    #[test]
    fn a_round_reports_nearest_rank_percentiles() {
        let round = ProbeRound {
            samples_ns: (1..=100).rev().collect(),
            expected_calls: 0,
            counters: DispatchCounters::default(),
            missed: 0,
            guests: Vec::new(),
            aborted: None,
        };
        assert_eq!((round.percentile_ns(50.0), round.percentile_ns(95.0), round.percentile_ns(99.0)), (50, 95, 99));
        assert_eq!(ProbeRound { samples_ns: Vec::new(), ..round }.percentile_ns(50.0), 0);
    }

    /// Behaviour: the budget holds strictly under its limit; at the limit, above it or NaN it fails, naming the
    /// frame. Why: `--check-budget` turns this into the exit status of the CI gate.
    #[test]
    fn budget_check_fails_at_or_above_the_budget() {
        assert!(check_budget(49.9, 50.0).is_ok());
        assert!(check_budget(0.0, 50.0).is_ok());
        let at = check_budget(50.0, 50.0).expect_err("at the budget fails");
        assert!(at.contains(FRAME) && at.contains("50.000"), "{at}");
        assert!(check_budget(73.0, 50.0).is_err());
        assert!(check_budget(f64::NAN, 50.0).is_err());
        assert!(check_budget(10.0, 5.0).is_err(), "the budget is the one given");
    }

    fn measurement(name: &str, ops_per_iter: u64, p50_ns: f64) -> Measurement {
        Measurement {
            name: name.to_owned(),
            ops_per_iter,
            iters_per_sample: 1,
            samples: 1,
            stats: Stats { p50: p50_ns, ..Stats::default() },
            checksum: 0,
            deterministic: true,
        }
    }

    /// Behaviour: the frame's p50 is read by name and converted from ns per operation to us per frame.
    #[test]
    fn frame_p50_is_read_from_the_report() {
        let report = Report::new(
            Config::QUICK,
            vec![measurement("wasm_mods/subscribed_abi2_call", 1, 999_000.0), measurement(FRAME, 2, 12_500.0)],
        );
        assert_eq!(frame_p50_us(&report), Some(25.0));
        assert_eq!(frame_p50_us(&Report::new(Config::QUICK, Vec::new())), None);
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// Behaviour: the WASM options are taken out and the rest is kept in order; the budget defaults to 50 us.
    #[test]
    fn wasm_options_are_split_from_the_common_ones() {
        let (o, rest) = split_args(args(&["--quick", "--wasm-mods", "--json", "-"])).unwrap();
        assert_eq!(o, WasmModsOptions { enabled: true, check_budget: false, budget_us: 50.0, probe: None });
        assert_eq!(rest, args(&["--quick", "--json", "-"]));
        let (o, rest) = split_args(args(&["--wasm-mods", "--check-budget", "--budget-us", "42.5"])).unwrap();
        assert_eq!(o, WasmModsOptions { enabled: true, check_budget: true, budget_us: 42.5, probe: None });
        assert!(rest.is_empty());
        let (o, _) = split_args(args(&["--wasm-mods", "--wasm-mods-probe", "probe.json"])).unwrap();
        assert_eq!(o.probe.as_deref(), Some(Path::new("probe.json")));
        let (o, rest) = split_args(args(&["--list"])).unwrap();
        assert_eq!(o, WasmModsOptions::default());
        assert_eq!(rest, args(&["--list"]));
    }

    /// Behaviour: a budget without `--wasm-mods`, a missing or non-positive budget are errors.
    #[test]
    fn bad_wasm_options_are_rejected() {
        for bad in [
            &["--check-budget"][..],
            &["--budget-us", "10"],
            &["--wasm-mods", "--budget-us"],
            &["--wasm-mods", "--budget-us", "0"],
            &["--wasm-mods", "--budget-us", "-3"],
            &["--wasm-mods", "--budget-us", "fast"],
            &["--wasm-mods", "--budget-us", "inf"],
            &["--wasm-mods-probe", "probe.json"],
            &["--wasm-mods", "--wasm-mods-probe"],
        ] {
            assert!(split_args(args(bad)).is_err(), "accepted {bad:?}");
        }
    }
}
