//! The site layer: with nothing installed every site returns its default and never builds the event; an installed
//! mod sees month and spawn; its commands reach `apply` in order; a call made while a site runs gets the default.
//! The sites share one process-wide flag, so these tests run one at a time.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;

use av_mods::site::{self, Session};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{
    API, CellXZ, Command, Date, Edge, Flow, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, SimHost,
    VehicleSpawnEvent, ZoneType,
};

/// Shared with `live.rs`: both drive the one process-wide `ACTIVE` flag.
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const MANIFEST: &str = "id = \"probe\"\nname = \"probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[native]\nbuild = \"test\"\n";

/// Deposits 5 then withdraws 2 on a month, and cancels every spawn.
struct Probe;

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::VehicleSpawn);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(5))));
        host.command(Command::Economy(EconomyCommand::Withdraw(Money(2))));
    }
    fn vehicle_spawn(&self, _host: &mut dyn SimHost, _e: &mut VehicleSpawnEvent) -> Flow {
        Flow::Cancel
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Probe) } }
}

/// A world that remembers the commands it was handed and, when asked, makes a site call from inside one.
#[derive(Default)]
struct World {
    applied: Rc<RefCell<Vec<Command>>>,
    nested: Option<Rc<Cell<Option<Flow>>>>,
}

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
    fn apply_command(&self, _owner: &str, command: &Command) -> Result<(), String> {
        self.applied.borrow_mut().push(command.clone());
        if let Some(inner) = &self.nested {
            inner.set(Some(site::vehicle_spawn(spawn_event)));
        }
        Ok(())
    }
}

fn load(enabled: bool) -> Mods {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    if enabled {
        choices.set_enabled(ModId::new("probe").expect("a valid id"), true);
        choices.set_trusted("probe@1.0.0".to_owned(), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn month_event() -> MonthEvent {
    MonthEvent { date: Date::default() }
}

fn spawn_event() -> VehicleSpawnEvent {
    VehicleSpawnEvent { cell: CellXZ { x: 1, z: 1 }, layer: 0, path_type: 1, edge: Edge::West, lane: 0, density: 0.0 }
}

#[test]
fn with_nothing_installed_every_site_is_the_default_and_builds_no_event() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(site::uninstall().is_none());
    assert!(!site::active());
    let built = Cell::new(0);
    site::month(|| {
        built.set(built.get() + 1);
        month_event()
    });
    let flow = site::vehicle_spawn(|| {
        built.set(built.get() + 1);
        spawn_event()
    });
    assert_eq!(flow, Flow::Continue);
    assert_eq!(built.get(), 0);
    assert!(site::with_mods(|_| ()).is_none());
}

#[test]
fn an_installed_mod_sees_month_and_spawn_and_its_commands_reach_apply_in_order() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let world = World::default();
    let applied = Rc::clone(&world.applied);
    site::install(Session { mods: load(true), world: Box::new(world) });
    assert!(site::active());
    site::month(month_event);
    assert_eq!(
        *applied.borrow(),
        vec![Command::Economy(EconomyCommand::Deposit(Money(5))), Command::Economy(EconomyCommand::Withdraw(Money(2)))]
    );
    assert_eq!(site::vehicle_spawn(spawn_event), Flow::Cancel);
    assert!(site::uninstall().is_some());
    assert!(!site::active());
}

#[test]
fn a_session_without_a_loaded_mod_stays_off() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    site::install(Session { mods: load(false), world: Box::new(World::default()) });
    assert!(!site::active());
    let built = Cell::new(false);
    site::month(|| {
        built.set(true);
        month_event()
    });
    assert!(!built.get());
    site::uninstall();
}

#[test]
fn a_site_called_while_commands_are_applied_gets_the_default() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = Rc::new(Cell::new(None));
    // The mod cancels every spawn, so a reentrant spawn would answer Cancel if it reached the mod.
    let world = World { nested: Some(Rc::clone(&inner)), ..World::default() };
    site::install(Session { mods: load(true), world: Box::new(world) });
    site::month(month_event);
    assert_eq!(inner.get(), Some(Flow::Continue));
    site::uninstall();
}
