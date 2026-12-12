//! The car-density site with traffic mods: a whole-cell `EdgeTable` answer is taken as is (transposed once for a
//! reverse read) and spares every per-pair `EdgeDensity` call; when every table provider declines, the per-pair
//! hook runs as before. Native mods are installed on the site; the calls are counted by the runtime itself.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{
    API, CellXZ, Date, Edge, EdgeDensityEvent, EdgeTableEvent, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef,
    Registrar, SimHost, SimView, TripGoalCostEvent, ZoneType,
};

use super::{TRAVEL_CAR, mod_edge_density};

/// The site's session lives on the test's thread, but whether a hook is wanted is process-wide: the tests of this
/// module take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// What the entry of a cell holds before any mod: asymmetric, and unlike every table a mod answers below.
const ORIGINAL: [[u16; 4]; 4] =
    [[100, 101, 102, 103], [110, 111, 112, 113], [120, 121, 122, 123], [130, 131, 132, 133]];

/// The table [`Asym`] answers: `10 * from + to + 1`, so no entry equals its transpose's.
const ASYM: [[u16; 4]; 4] = [[1, 2, 3, 4], [11, 12, 13, 14], [21, 22, 23, 24], [31, 32, 33, 34]];

fn transpose(table: [[u16; 4]; 4]) -> [[u16; 4]; 4] {
    std::array::from_fn(|from| std::array::from_fn(|to| table[to][from]))
}

/// Answers every car cell with [`ASYM`].
#[derive(Default)]
struct Asym;

impl Hooks for Asym {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeTable);
    }
    fn edge_table(&self, _view: &dyn SimView, e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        assert_eq!(e.travel, 1, "the site asks for car traffic only");
        Some(ASYM)
    }
}

/// Answers every cell with 99 everywhere.
#[derive(Default)]
struct Nines;

impl Hooks for Nines {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeTable);
    }
    fn edge_table(&self, _view: &dyn SimView, _e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        Some([[99; 4]; 4])
    }
}

/// Listens to the table hook and declines every cell.
#[derive(Default)]
struct Declines;

impl Hooks for Declines {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeTable);
    }
}

/// Answers every pair with 50.
#[derive(Default)]
struct Fifty;

impl Hooks for Fifty {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, _e: &EdgeDensityEvent) -> Option<f32> {
        Some(50.0)
    }
}

/// Answers only the pair west -> east, with 7.5.
#[derive(Default)]
struct WestEast;

impl Hooks for WestEast {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, e: &EdgeDensityEvent) -> Option<f32> {
        (e.from == Edge::West && e.to == Edge::East).then_some(7.5)
    }
}

/// Answers the pair (from, to) with `4 * from + to + 0.5`: every answer is a tie.
#[derive(Default)]
struct Halves;

impl Hooks for Halves {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, e: &EdgeDensityEvent) -> Option<f32> {
        assert!(!e.both, "the site asks one direction");
        let n = u8::try_from(4 * e.from.index() + e.to.index()).expect("below 16");
        Some(f32::from(n) + 0.5)
    }
}

/// The ties of [`Halves`] rounded half to even, written out: `n + 0.5` becomes `n` for an even `n`, else `n + 1`.
const HALVES_ROUNDED: [[u16; 4]; 4] = [[0, 2, 2, 4], [4, 6, 6, 8], [8, 10, 10, 12], [12, 14, 14, 16]];

/// Answers every cell with [`HALVES_ROUNDED`].
#[derive(Default)]
struct HalvesTable;

impl Hooks for HalvesTable {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeTable);
    }
    fn edge_table(&self, _view: &dyn SimView, _e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        Some(HALVES_ROUNDED)
    }
}

/// Listens to the month only.
#[derive(Default)]
struct Idle;

impl Hooks for Idle {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, _host: &mut dyn SimHost, _e: &mut MonthEvent) {}
}

/// Asks for the trip goal cost and declines it.
#[derive(Default)]
struct Costs;

impl Hooks for Costs {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::TripGoalCost);
    }
    fn trip_goal_cost(&self, _view: &dyn SimView, _e: &TripGoalCostEvent) -> Option<f32> {
        None
    }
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

/// The entry of a native mod of type `H`.
fn entry<H: Hooks + Default + 'static>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
}

/// A native mod `id` with the `traffic` capability whose hooks are `H`. Mods without a load rule load in id order.
fn linked<H: Hooks + Default + 'static>(id: &str) -> Linked {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\ncapabilities = \
         [\"traffic\"]\n[native]\nbuild = \"test\"\n"
    );
    Linked { manifest: Box::leak(text.into_boxed_str()), entry: entry::<H>, locales: &[] }
}

/// An installed site session; dropping it uninstalls the session and lets the next test in.
struct Installed {
    _turn: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

impl Drop for Installed {
    fn drop(&mut self) {
        av_mods::site::uninstall();
    }
}

/// Loads the mods of `linked`, all on and trusted, and installs them on the site of this thread.
fn install(linked: Vec<Linked>) -> Installed {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    av_mods::site::uninstall();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), linked);
    av_mods::site::install(av_mods::site::Session { mods, world: Box::new(World) });
    Installed { _turn: turn, _dir: dir }
}

fn load(dir: &Path, linked: Vec<Linked>) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let ids: Vec<String> = linked.iter().map(|l| l.manifest.split('"').nth(1).expect("an id").to_owned()).collect();
    let mut choices = Choices::default();
    for id in &ids {
        choices.set_enabled(ModId::new(id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    for id in &ids {
        assert!(mods.is_running(id), "{id}: {:?}", mods.problems());
    }
    mods
}

/// The calls the mod `id` has run so far.
fn calls(id: &str) -> u64 {
    av_mods::site::with_mods(|mods| mods.stats(id).expect("loaded").calls).expect("a session is installed")
}

/// The runtime's (calls, visited) since the last reset, and a reset.
fn take_counters() -> (u64, u64) {
    av_mods::site::with_mods(|mods| {
        let counters = mods.dispatch_counters();
        mods.reset_dispatch_counters();
        (counters.calls, counters.visited)
    })
    .expect("a session is installed")
}

fn density(rev: bool) -> Option<[[u16; 4]; 4]> {
    mod_edge_density(5, 9, TRAVEL_CAR, rev, &ORIGINAL)
}

/// Behaviour: a forward read returns the provider's table as is and a reverse read its transpose (`out[from][to] =
/// table[to][from]`, as the per-pair path asks `(to, from)`); each read is one call.
/// Why: the table is asymmetric (a one-way street), so a missing or doubled transpose swaps the directions.
#[test]
fn an_asymmetric_table_answers_forward_and_its_transpose_reverse() {
    let _site = install(vec![linked::<Asym>("table")]);
    assert_eq!(density(false), Some(ASYM));
    assert_eq!(density(true), Some(transpose(ASYM)));
    assert_ne!(ASYM, transpose(ASYM));
    assert_eq!(calls("table"), 2);
}

/// Behaviour: a table answer is the whole cell: the per-pair provider is never asked, even when it loads first.
/// Why: no double processing; the first complete table wins over per-pair answers regardless of load order.
#[test]
fn a_table_answer_skips_every_pair_call() {
    let _site = install(vec![linked::<Fifty>("a_pairs"), linked::<Asym>("b_table")]);
    assert_eq!(density(false), Some(ASYM));
    assert_eq!(density(true), Some(transpose(ASYM)));
    assert_eq!(calls("a_pairs"), 0);
    assert_eq!(calls("b_table"), 2);
}

/// Behaviour: when every table provider declines, the sixteen per-pair calls run as before: the one pair answered
/// (7.5, rounded half to even to 8) replaces its entry and every other entry keeps the original; a reverse read
/// puts the answer for (west, east) at [east][west]. With no pair answered either, the cell is unchanged (`None`).
/// Why: a partial override must fall back per pair, never to "no change" for the whole cell.
#[test]
fn declined_tables_fall_back_to_pairs_with_partial_overrides() {
    let site = install(vec![linked::<Declines>("a_decline"), linked::<WestEast>("b_pairs")]);
    let mut forward = ORIGINAL;
    forward[0][2] = 8;
    assert_eq!(density(false), Some(forward));
    assert_eq!((calls("a_decline"), calls("b_pairs")), (1, 16));
    let mut reverse = ORIGINAL;
    reverse[2][0] = 8;
    assert_eq!(density(true), Some(reverse));
    assert_eq!((calls("a_decline"), calls("b_pairs")), (2, 32));
    drop(site);

    let _site = install(vec![linked::<Declines>("a_decline")]);
    assert_eq!(density(false), None);
    assert_eq!(calls("a_decline"), 1);
}

/// Behaviour: table providers are asked in load order and the first complete table is the answer: a decliner first
/// is asked, the next provider answers, and the one after it is never asked.
/// Why: the replacement contract, first `Some` wins.
#[test]
fn the_first_complete_table_wins_in_load_order() {
    let site = install(vec![linked::<Declines>("a_decline"), linked::<Asym>("b_asym"), linked::<Nines>("c_nines")]);
    assert_eq!(density(false), Some(ASYM));
    assert_eq!((calls("a_decline"), calls("b_asym"), calls("c_nines")), (1, 1, 0));
    drop(site);

    let _site = install(vec![linked::<Asym>("b_asym"), linked::<Nines>("a_nines")]);
    assert_eq!(density(true), Some([[99; 4]; 4]));
    assert_eq!((calls("a_nines"), calls("b_asym")), (1, 0));
}

/// Behaviour: a table holding the per-pair answers rounded half to even gives the cell the per-pair path gives, in
/// both directions.
/// Why: a mod moving from sixteen pair answers to one table must not change a single entry.
#[test]
fn a_table_of_rounded_pairs_matches_the_pair_path_both_ways() {
    let site = install(vec![linked::<Halves>("pairs")]);
    let by_pairs = (density(false), density(true));
    assert_eq!(calls("pairs"), 32);
    drop(site);
    assert_eq!(by_pairs, (Some(HALVES_ROUNDED), Some(transpose(HALVES_ROUNDED))));

    let _site = install(vec![linked::<HalvesTable>("table")]);
    assert_eq!((density(false), density(true)), by_pairs);
    assert_eq!(calls("table"), 2);
}

/// Behaviour: a full 64 × 64 sweep of forward reads with a complete table costs exactly one call per cell per table
/// provider asked (a decliner first and the answering provider: 4,096 each), never reaches the per-pair provider,
/// and visits only the two table subscribers per cell (the idle mods are never walked).
/// Why: the plan's budget, at most 4,096 guest calls per provider for a whole-city sweep.
#[test]
fn a_full_sweep_with_a_complete_table_costs_one_call_per_cell_per_provider() {
    let mut mods = vec![linked::<Declines>("a_decline"), linked::<Fifty>("b_pairs"), linked::<Asym>("c_table")];
    mods.extend((0..8).map(|n| linked::<Idle>(&format!("idle_{n}"))));
    let _site = install(mods);
    take_counters();
    for x in 0..64 {
        for z in 0..64 {
            assert_eq!(mod_edge_density(x, z, TRAVEL_CAR, false, &ORIGINAL), Some(ASYM));
        }
    }
    assert_eq!((calls("a_decline"), calls("b_pairs"), calls("c_table")), (4096, 0, 4096));
    assert_eq!(take_counters(), (2 * 4096, 2 * 4096));
}

/// Behaviour: with no table or pair listener (a mod on, listening to other hooks) and for any travel type but cars,
/// the site changes nothing and the runtime is never entered: no call, no subscriber visited.
/// Why: vanilla play must take the same path as with no mod, bit for bit.
#[test]
fn without_a_traffic_listener_the_site_asks_nothing() {
    let site = install(vec![linked::<Idle>("idle")]);
    take_counters();
    assert_eq!((density(false), density(true)), (None, None));
    assert_eq!(take_counters(), (0, 0));
    drop(site);

    let _site = install(vec![linked::<Asym>("table"), linked::<Fifty>("pairs")]);
    for travel in [0, 2, 3, 7] {
        assert_eq!(mod_edge_density(5, 9, travel, false, &ORIGINAL), None);
    }
    assert_eq!((calls("table"), calls("pairs")), (0, 0));
}

/// Behaviour: listening to the table and pair hooks keeps the background trip worker on (the density site is read on
/// the main thread only); listening to the trip goal cost turns it off.
/// Why: only `TripGoalCost` is asked from inside a trip search.
#[test]
fn only_trip_goal_cost_keeps_the_trip_worker_off() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let sim = crate::traffic_simulator::TrafficSimulator::new();
    sim.force_trip_worker(Some(true));
    let site = install(vec![linked::<Asym>("table"), linked::<Fifty>("pairs")]);
    assert!(sim.trip_worker_enabled());
    drop(site);

    let _site = install(vec![linked::<Costs>("costs")]);
    assert!(!sim.trip_worker_enabled());
}
