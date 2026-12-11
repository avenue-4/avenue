//! Calls: the order of mods, the stop rules of each kind, commands in queue order, a panic, throttling.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{CellXZ, Date, Money, ObjRef, ZoneType};

/// A manifest of a native mod; `$extra` is a table that goes before `[native]`.
macro_rules! manifest {
    ($id:literal, $version:literal, $extra:literal) => {
        concat!(
            "id = \"",
            $id,
            "\"\nname = \"",
            $id,
            "\"\nversion = \"",
            $version,
            "\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n",
            $extra,
            "[native]\nbuild = \"test\"\n"
        )
    };
}

struct World {
    population: u32,
}

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
    }
    fn residential_population(&self) -> u32 {
        self.population
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        Some(ZoneType(1))
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

/// Loads the linked mods with the given (id, version) enabled and trusted, in a fresh folder.
fn start(dir: &Path, linked: Vec<Linked>, enabled: &[(&str, &str)], timing: Timing) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

use std::time::Duration;

use av_mods::{ModStatus, Order, RunState};
use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{
    API, Command, DayEvent, Edge, EdgeDensityEvent, Flow, Hook, Hooks, LotConfigId, MonthEvent, NativeMod,
    PlaceLotEvent, Registrar, SimHost, SimView, TickEvent,
};

const A: &str = manifest!("a", "1.0.0", "");
const B: &str = manifest!("b", "1.0.0", "[load]\nafter = [\"a\"]\n");
const C: &str = manifest!("c", "1.0.0", "[load]\nafter = [\"b\"]\n");
const P: &str = manifest!("p", "1.0.0", "[load]\nafter = [\"a\"]\n");
const SLOW: &str = manifest!("slow", "1.0.0", "");

/// A mod that deposits `N` on a month and `N * 10` on a lot, answers a density when `D` is not zero, and cancels
/// a lot when `CANCEL` is set.
struct Fixed<const N: i64, const D: u8, const CANCEL: bool>;

impl<const N: i64, const D: u8, const CANCEL: bool> Hooks for Fixed<N, D, CANCEL> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::PlaceLot);
        r.subscribe(Hook::EdgeDensity);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(N))));
    }
    fn place_lot(&self, host: &mut dyn SimHost, _e: &mut PlaceLotEvent) -> Flow {
        host.command(Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(N * 10))));
        if CANCEL { Flow::Cancel } else { Flow::Continue }
    }
    fn edge_density(&self, _view: &dyn SimView, _e: &avenue_mod_api::EdgeDensityEvent) -> Option<f32> {
        (D != 0).then_some(f32::from(D) / 2.0)
    }
}

struct Panicky;

impl Hooks for Panicky {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(100))));
        panic!("boom");
    }
}

struct Slow;

impl Hooks for Slow {
    fn register(&self, r: &mut dyn Registrar) {
        r.share(0.01);
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::Month);
        r.subscribe(Hook::PlaceLot);
    }
    fn tick(&self, _host: &mut dyn SimHost, _e: &mut TickEvent) {
        std::thread::sleep(Duration::from_millis(2));
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(1))));
    }
    fn place_lot(&self, host: &mut dyn SimHost, _e: &mut PlaceLotEvent) -> Flow {
        host.command(Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(2))));
        Flow::Continue
    }
}

fn entry_a() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Fixed::<1, 0, false>) } }
}
fn entry_b() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Fixed::<2, 5, true>) } }
}
fn entry_c() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Fixed::<3, 9, true>) } }
}
fn entry_p() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Panicky) } }
}
fn entry_slow() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Slow) } }
}

/// The commands of the orders a call queued, in order.
fn commands(orders: &[Order]) -> Vec<Command> {
    orders.iter().map(|order| order.command.clone()).collect()
}

fn deposits(values: &[i64]) -> Vec<Command> {
    values.iter().map(|value| Command::Economy(EconomyCommand::Deposit(avenue_mod_api::Money(*value)))).collect()
}

fn three() -> Mods {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: A, entry: entry_a },
        Linked { locales: &[], manifest: B, entry: entry_b },
        Linked { locales: &[], manifest: C, entry: entry_c },
    ];
    start(dir.path(), linked, &[("a", "1.0.0"), ("b", "1.0.0"), ("c", "1.0.0")], Timing::Deterministic)
}

fn month_event() -> MonthEvent {
    MonthEvent { date: Date::default() }
}

fn lot_event() -> PlaceLotEvent {
    PlaceLotEvent { lot: LotConfigId(1), cell: CellXZ { x: 0, z: 0 }, zone: ZoneType(1) }
}

#[test]
fn a_notice_reaches_every_subscriber_in_load_order() {
    let mut mods = three();
    let mut out = Vec::new();
    mods.month(&World { population: 0 }, &mut month_event(), &mut out);
    assert_eq!(commands(&out), deposits(&[1, 2, 3]));
}

#[test]
fn the_first_cancel_stops_the_rest_and_keeps_the_commands_already_made() {
    let mut mods = three();
    let mut out = Vec::new();
    let flow = mods.place_lot(&World { population: 0 }, &mut lot_event(), &mut out);
    assert_eq!(flow, Flow::Cancel);
    assert_eq!(commands(&out), deposits(&[10, 20]));
}

#[test]
fn the_first_answer_wins_a_replacement() {
    let mut mods = three();
    let event =
        EdgeDensityEvent { cell: CellXZ { x: 0, z: 0 }, from: Edge::West, to: Edge::East, travel: 0, both: false };
    assert_eq!(mods.edge_density(&World { population: 0 }, &event), Some(2.5));
}

#[test]
fn a_panicking_hook_disables_its_mod_and_drops_its_commands() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: A, entry: entry_a },
        Linked { locales: &[], manifest: P, entry: entry_p },
    ];
    let mut mods = start(dir.path(), linked, &[("a", "1.0.0"), ("p", "1.0.0")], Timing::Deterministic);
    let mut out = Vec::new();
    mods.month(&World { population: 0 }, &mut month_event(), &mut out);
    assert_eq!(commands(&out), deposits(&[1]));
    let status = mods.rows().into_iter().find(|row| row.id.as_str() == "p").expect("the row exists").status;
    assert_eq!(status, ModStatus::Loaded(RunState::Disabled(av_mods::Disabled::Panicked("boom".to_owned()))));
    assert_eq!(mods.load_order().len(), 1);
    out.clear();
    mods.month(&World { population: 0 }, &mut month_event(), &mut out);
    assert_eq!(commands(&out), deposits(&[1]));
}

#[test]
fn a_throttled_mod_misses_notices_but_not_cancellables() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: SLOW, entry: entry_slow }];
    let mut mods = start(dir.path(), linked, &[("slow", "1.0.0")], Timing::Play);
    let world = World { population: 0 };
    let mut out = Vec::new();
    for _ in 0..3 {
        mods.tick(&world, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    }
    let status = mods.rows().into_iter().next().expect("one row").status;
    assert_eq!(status, ModStatus::Loaded(RunState::Throttled(4)));
    mods.month(&world, &mut month_event(), &mut out);
    assert!(out.is_empty(), "{out:?}");
    mods.place_lot(&world, &mut lot_event(), &mut out);
    assert_eq!(commands(&out), deposits(&[2]));
}

#[test]
fn an_event_nobody_subscribed_to_costs_no_call() {
    let mut mods = three();
    let mut out = Vec::new();
    mods.day_ready(&World { population: 0 }, &mut DayEvent { date: Date::default() }, &mut out);
    assert!(out.is_empty(), "{out:?}");
    assert!(!mods.wants(Hook::DayReady));
}
