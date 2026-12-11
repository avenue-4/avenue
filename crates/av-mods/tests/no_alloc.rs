//! A site with no subscriber is one bit test: it makes no call and allocates nothing, so a game with no mod on
//! the hook pays nothing for it, also while another hook's mod runs.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use std::io::Write;
use std::sync::Mutex;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, Session};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{
    API, BuildMenuEvent, CarInstance, CellRect, CellXZ, Date, Edge, EdgeDensityEvent, ExemplarLoadedEvent, Flow, Hook,
    Hooks, Money, MonthEvent, NativeMod, ObjRef, OrdinanceAvailableEvent, QueryEvent, QueryTarget, Registrar,
    ResourceEvent, SoundScope, Tgi, TickEvent, TrafficFrameEvent, VehicleDespawnEvent, VehicleId, VehicleSpawnEvent,
    ZoneChangedEvent, ZoneKind, ZoneType,
};

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is passed to the system allocator unchanged; the counter does not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: the caller keeps `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` came from `System.alloc` with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The sites share process-wide flags, so the tests that install a session run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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

#[test]
fn sites_without_subscribers_allocate_nothing() {
    let mut mods = Mods::none();
    let mut out = Vec::new();
    let query = QueryEvent { target: QueryTarget::Lot { id: ObjRef::from_raw(1) }, tooltip: true };
    let menu = BuildMenuEvent { menu: 1, items: Vec::new() };
    let exemplar = ExemplarLoadedEvent { tgi: Tgi::default(), properties: Vec::new() };
    let resource = ResourceEvent { tgi: Tgi::default() };
    let ordinance = OrdinanceAvailableEvent { id: 1 };
    let mut zone = ZoneChangedEvent { rect: CellRect::default(), zone: ZoneKind::None };
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..1000 {
        assert!(mods.query_lines(&World, &query, &mut out).is_empty());
        assert!(mods.build_menu_items(&World, &menu, &mut out).is_empty());
        assert!(mods.exemplar_loaded(&World, &exemplar, &mut out).is_empty());
        assert_eq!(mods.resource_override(&World, &resource, &mut out), None);
        assert_eq!(mods.ordinance_available(&World, &ordinance, &mut out), None);
        mods.zone_changed(&World, &mut zone, &mut out);
        mods.notify_plugins_loaded(&World, &mut out);
        let mut candidate_flow = Flow::Continue;
        if mods.wants(avenue_mod_api::Hook::GrowthCandidate) {
            candidate_flow = Flow::Cancel;
        }
        assert_eq!(candidate_flow, Flow::Continue);
        assert!(!mods.is_sound_suppressed(1, SoundScope::Everywhere));
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
    assert!(out.is_empty());
}

const MANIFEST: &str = "id = \"probe\"\nname = \"probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"traffic\"]\n[native]\nbuild = \"test\"\n";

/// Listens to `Month` only.
struct MonthOnly;

impl Hooks for MonthOnly {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

fn month_only() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(MonthOnly) } }
}

/// Installs a session whose one mod, on and trusted, is `entry` under `manifest`; the folder is kept alive by the
/// caller.
fn install(manifest: &'static str, entry: fn() -> NativeMod) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("probe").expect("a valid id"), true);
    choices.set_trusted("probe@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    site::install(Session { mods, world: Box::new(World) });
    assert!(site::active(), "the probe runs");
    dir
}

#[test]
fn sites_without_subscribers_allocate_nothing_with_a_running_mod() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _dir = install(MANIFEST, month_only);
    let cell = CellXZ { x: 1, z: 1 };
    let density = || EdgeDensityEvent { cell, from: Edge::West, to: Edge::East, travel: 0, both: false };
    let spawn = || VehicleSpawnEvent { cell, layer: 0, path_type: 1, edge: Edge::West, lane: 0, density: 0.0 };
    let mut cars: Vec<CarInstance> = Vec::new();
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..10_000 {
        assert_eq!(site::edge_density(density), None);
        assert_eq!(site::vehicle_spawn(spawn), Flow::Continue);
        site::vehicle_despawn(|| VehicleDespawnEvent { vehicle: VehicleId(1), cell, path_type: 1, immediate: false });
        site::traffic_frame(|| TrafficFrameEvent { seconds: 0.016, view: CellRect::default() }, &mut cars);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
    assert!(cars.is_empty());
    assert!(site::uninstall().is_some());
}

/// Loads the `abi2_echo` guest (ABI v2, listening to `Month`) from its package, on and running.
fn load_abi2(dir: &std::path::Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let code = wat::parse_file("tests/fixtures/abi2_echo.wat").expect("valid text");
    let manifest =
        "id = \"echo\"\nname = \"echo\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = []\n";
    let file = std::fs::File::create(paths.mods_dir.join(format!("echo.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("echo").expect("a valid id"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// Behaviour: once warm, a `Month` call to a subscribed ABI v2 wasm mod makes no allocation on the host: the event is
/// encoded into a reused buffer, written into the guest's inbox, and the answer read in place.
#[test]
fn a_subscribed_wasm_hook_call_allocates_nothing_on_the_host_after_warmup() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_abi2(dir.path());
    assert!(mods.wants(Hook::Month), "the guest runs: {:?}", mods.problems());
    let mut out = Vec::new();
    let mut event = MonthEvent { date: Date::default() };
    for _ in 0..10 {
        mods.month(&World, &mut event, &mut out);
    }
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..1000 {
        mods.month(&World, &mut event, &mut out);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get) - before, 0);
    assert_eq!(mods.stats("echo").expect("loaded").calls, 1010);
    assert!(out.is_empty());
}

/// Behaviour: once warm, a tick with a running wasm mod that does not listen to `Tick` allocates nothing: the step's
/// accounting walks the load order in place and the rules snapshot is published only when one changed.
#[test]
fn a_tick_with_a_running_mod_allocates_nothing_after_warmup() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_abi2(dir.path());
    assert!(mods.has_running());
    let mut out = Vec::new();
    let mut event = TickEvent { date: Date::default(), speed: 1 };
    for _ in 0..10 {
        mods.tick(&World, &mut event, 16.0, &mut out);
    }
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..1000 {
        mods.tick(&World, &mut event, 16.0, &mut out);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get) - before, 0);
}
