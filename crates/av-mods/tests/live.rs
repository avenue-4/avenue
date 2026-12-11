//! Live toggles from outside the host: a `ModControl` sent from another thread is applied by `site::frame` (also
//! while the city is paused) and moves the `ACTIVE` flag; code mods toggle live, content mods wait for a restart.
//! This exists only in Avenue, since the original game has no mods; the rules are in `runtime/live.rs`.

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION};
use av_mods::site::{self, Session};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModControl, ModError, ModId, ModPaths, ModStatus, Mods, RunState,
    Timing, ToggleMode, WorldView, run_inline,
};
use avenue_mod_api::{
    API, CellXZ, Command, Date, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, SimHost, ZoneType,
};
use zip::write::SimpleFileOptions;

use super::site::ONE_AT_A_TIME;
use avenue_mod_api::EconomyCommand;

const PROBE: &str = "id = \"probe\"\nname = \"probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[native]\nbuild = \"test\"\n";

/// Deposits 5 on a month, and 1 when it is enabled live.
struct Probe;

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::Enabled);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(5))));
    }
    fn enabled(&self, host: &mut dyn SimHost) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(1))));
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Probe) } }
}

/// A world that remembers the commands it was handed.
#[derive(Default)]
struct World {
    applied: Rc<RefCell<Vec<Command>>>,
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
    fn paused(&self) -> bool {
        true
    }
    fn apply_command(&self, _owner: &str, command: &Command) -> Result<(), String> {
        self.applied.borrow_mut().push(command.clone());
        Ok(())
    }
}

/// Writes a content mod's package: a manifest and one content file.
fn content_package(dir: &Path, id: &str) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n"
    );
    let file = std::fs::File::create(dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(MANIFEST_FILE, SimpleFileOptions::default()).expect("start");
    zip.write_all(manifest.as_bytes()).expect("write");
    zip.start_file("content/lots.dat", SimpleFileOptions::default()).expect("start");
    zip.write_all(b"DBPF").expect("write");
    zip.finish().expect("finish");
}

/// Loads with the probe trusted but off, and a content mod in the folder, off too.
fn load(dir: &Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    content_package(&paths.mods_dir, "lots");
    let mut choices = Choices::default();
    choices.set_trusted("probe@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: PROBE, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

#[test]
fn a_control_sent_from_another_thread_is_applied_by_frame_while_paused() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path());
    let control = mods.control();
    let world = World::default();
    let applied = Rc::clone(&world.applied);
    site::install(Session { mods, world: Box::new(world) });
    assert!(!site::active(), "no mod is on at the start");
    site::month(|| MonthEvent { date: Date::default() });
    assert!(applied.borrow().is_empty());

    let sender = std::thread::spawn(move || control.send(ModControl::Enable("probe".to_owned())));
    assert!(sender.join().expect("the thread ran"));
    assert!(!site::active(), "nothing changes before the frame drains the queue");
    site::frame(0.016);
    assert!(site::active(), "the frame applied the enable and recomputed ACTIVE");
    assert_eq!(*applied.borrow(), [Command::Economy(EconomyCommand::Deposit(Money(1)))], "Enabled reached the mod");
    site::month(|| MonthEvent { date: Date::default() });
    assert_eq!(applied.borrow().last(), Some(&Command::Economy(EconomyCommand::Deposit(Money(5)))), "it serves Month");

    let control = site::with_mods(|m| m.control()).expect("installed");
    assert!(control.send(ModControl::Disable("probe".to_owned())));
    site::frame(0.016);
    assert!(!site::active(), "the frame applied the disable");
    let count = applied.borrow().len();
    site::month(|| MonthEvent { date: Date::default() });
    assert_eq!(applied.borrow().len(), count, "an unloaded mod answers nothing");

    // A request that fails is recorded and the queue goes on.
    assert!(control.send(ModControl::Enable("lots".to_owned())));
    assert!(control.send(ModControl::Reload("ghost".to_owned())));
    assert!(control.send(ModControl::Enable("probe".to_owned())));
    site::frame(0.016);
    assert!(site::active());
    let problems = site::with_mods(|m| m.problems().iter().map(ToString::to_string).collect::<Vec<_>>()).expect("on");
    assert!(problems.iter().any(|p| p.contains("lots") && p.contains("next start")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("ghost")), "{problems:?}");
    site::uninstall();
}

#[test]
fn code_mods_toggle_live_and_content_mods_wait_for_a_restart() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path());
    let toggle = |mods: &Mods, id: &str| mods.rows().into_iter().find(|r| r.id.as_str() == id).expect("a row").toggle;
    assert_eq!(toggle(&mods, "probe"), ToggleMode::Live);
    assert_eq!(toggle(&mods, "lots"), ToggleMode::Restart);

    mods.set_enabled("probe", true).expect("saved");
    mods.set_enabled("lots", true).expect("saved");
    assert!(mods.needs_restart());
    assert!(mods.needs_restart_for("lots"));
    assert!(!mods.needs_restart_for("probe"), "a native mod applies live");
    assert_eq!(mods.pending_live(), [ModId::new("probe").expect("an id")]);

    mods.enable_live("probe").expect("enabled live");
    assert_eq!(mods.load_order(), [ModId::new("probe").expect("an id")]);
    assert!(mods.pending_live().is_empty());
    assert!(mods.needs_restart(), "the content mod still waits");
    assert!(matches!(mods.enable_live("lots"), Err(ModError::Live { .. })));
    assert!(matches!(mods.reload_live("lots"), Err(ModError::Live { .. })));
    assert_eq!(
        mods.rows().into_iter().find(|r| r.id.as_str() == "probe").expect("a row").status,
        ModStatus::Loaded(RunState::Running)
    );

    mods.set_enabled("lots", false).expect("saved");
    assert!(!mods.needs_restart(), "every saved choice is applied");
    mods.disable_live("probe").expect("disabled live");
    assert!(mods.load_order().is_empty());
    assert!(!mods.needs_restart());
    assert!(!ChoiceStore::in_folder(&dir.path().join("settings")).load().expect("readable").is_enabled("probe"));
}

#[test]
fn a_native_mod_without_trust_is_not_enabled_live() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path());
    mods.set_trusted("probe", false).expect("saved");
    let error = mods.enable_live("probe").expect_err("needs trust");
    assert!(error.to_string().contains("trust"), "{error}");
    assert!(mods.load_order().is_empty());
    assert!(!mods.has_running());
    mods.set_trusted("probe", true).expect("saved");
    mods.enable_live("probe").expect("trusted now");
    assert!(mods.has_running());
}

/// Behaviour: `site::wants` follows the running set: a hook of a mod enabled live is wanted after the frame that
/// applied the enable, and no longer after the frame that applied the disable. Why: a site checks the mirrored mask
/// before it touches the session, so a stale mask would skip a running mod or keep calling a stopped one.
#[test]
fn wants_follows_live_enable_and_disable() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path());
    let control = mods.control();
    site::install(Session { mods, world: Box::new(World::default()) });
    assert!(!site::wants(Hook::Month), "no mod is on at the start");

    assert!(control.send(ModControl::Enable("probe".to_owned())));
    assert!(!site::wants(Hook::Month), "nothing changes before the frame");
    site::frame(0.016);
    assert!(site::wants(Hook::Month) && site::wants(Hook::Enabled));
    assert!(!site::wants(Hook::Tick), "the probe does not listen to ticks");

    assert!(control.send(ModControl::Disable("probe".to_owned())));
    site::frame(0.016);
    assert!(!site::wants(Hook::Month) && !site::wants(Hook::Enabled));
    site::uninstall();
    assert!(!site::wants(Hook::Month));
}
