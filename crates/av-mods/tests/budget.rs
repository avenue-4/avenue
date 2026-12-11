//! Shares and charges seen from outside; the levels themselves are tested in `runtime/budget.rs`.

use av_mods::narrow::lossy_f32;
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

use av_mods::{ModStatus, Order, Refused, RunState};
use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{API, Command, Hook, Hooks, MonthEvent, NativeMod, Registrar, SimHost, TickEvent};

/// The commands of the orders a call queued, in order.
fn commands(orders: &[Order]) -> Vec<Command> {
    orders.iter().map(|order| order.command.clone()).collect()
}

const X: &str = manifest!("x", "1.0.0", "");
const Y: &str = manifest!("y", "1.0.0", "[load]\nafter = [\"x\"]\n");
const Z: &str = manifest!("z", "1.0.0", "[load]\nafter = [\"y\"]\n");

struct Sharing<const THOUSANDTHS: u32>;

impl<const THOUSANDTHS: u32> Hooks for Sharing<THOUSANDTHS> {
    fn register(&self, r: &mut dyn Registrar) {
        if THOUSANDTHS > 0 {
            r.share(lossy_f32(THOUSANDTHS) / 1000.0); // lossy on purpose
        }
        r.subscribe(Hook::Month);
        r.subscribe(Hook::Tick);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(1))));
    }
    fn tick(&self, _host: &mut dyn SimHost, _e: &mut TickEvent) {
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn thirty() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Sharing::<30>) } }
}
fn none() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Sharing::<0>) } }
}
fn one() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Sharing::<1>) } }
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

#[test]
fn shares_are_admitted_in_load_order_up_to_the_cap() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: X, entry: thirty },
        Linked { locales: &[], manifest: Y, entry: thirty },
        Linked { locales: &[], manifest: Z, entry: none },
    ];
    let enabled = [("x", "1.0.0"), ("y", "1.0.0"), ("z", "1.0.0")];
    let mut mods = start(dir.path(), linked, &enabled, Timing::Deterministic);
    assert_eq!(status(&mods, "x"), ModStatus::Loaded(RunState::Running));
    assert_eq!(status(&mods, "y"), ModStatus::Refused(Refused::ShareNotAdmitted { asked: 0.03 }));
    assert_eq!(status(&mods, "z"), ModStatus::Loaded(RunState::Running));
    let mut out = Vec::new();
    mods.month(&World { population: 0 }, &mut MonthEvent { date: Date::default() }, &mut out);
    assert_eq!(
        commands(&out),
        [Command::Economy(EconomyCommand::Deposit(Money(1))), Command::Economy(EconomyCommand::Deposit(Money(1)))]
    );
}

#[test]
fn in_deterministic_time_a_native_mod_is_never_charged() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: X, entry: one }];
    let mut mods = start(dir.path(), linked, &[("x", "1.0.0")], Timing::Deterministic);
    let mut out = Vec::new();
    for _ in 0..5 {
        mods.tick(&World { population: 0 }, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    }
    assert_eq!(status(&mods, "x"), ModStatus::Loaded(RunState::Running));
    let stats = mods.stats("x").expect("the mod loaded");
    assert_eq!(stats.overruns, 0);
    assert_eq!(stats.calls, 5);
}

#[test]
fn a_mod_without_a_declared_share_that_floods_a_hook_is_throttled() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: X, entry: none }];
    let mut mods = start(dir.path(), linked, &[("x", "1.0.0")], Timing::Play);
    let mut out = Vec::new();
    for _ in 0..4 {
        mods.tick(&World { population: 0 }, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    }
    assert_ne!(status(&mods, "x"), ModStatus::Loaded(RunState::Running), "2 ms of a 10 ms step is over the default");
    assert!(mods.stats("x").expect("the mod loaded").overruns > 0);
}
