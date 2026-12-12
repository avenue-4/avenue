//! This contract runs only in Avenue: a mod's command that needs the running app. `Region::OpenCity` opens a saved
//! city of the region on screen through the app's own region and `load_city`, as the player's launch of the tile does.
//!
//! The mod is a native mod written against the public SDK (`avenue-mod-api`) and linked into a mod host that replaces
//! the booted one, as a restart with that choice would. The binary's present tick runs the mods' frame and the frame
//! services (which carry out the commands the mods queued); the kernel does not, so the test runs them each frame as
//! that tick does. The original game has no mods, so there is no original to compare with.

use std::sync::Mutex;
use std::sync::PoisonError;

use av_e2e::{Game, child};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use avenue_mod_api::{API, Command, Hook, Hooks, NativeMod, RegionCommand, Registrar, SimHost};

const ID: &str = "app_probe";
const VERSION: &str = "1.0.0";
const MANIFEST: &str = "id = \"app_probe\"\nname = \"app_probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
                        kind = \"native\"\ncapabilities = [\"world-write\"]\n[native]\nbuild = \"test\"\n";

/// The city the test saves, leaves and has the mod open again.
const CITY: &str = "Opened By Mod";

/// The region tile the probe opens when the region screen comes up; none: it sends nothing.
static OPEN: Mutex<Option<[u32; 2]>> = Mutex::new(None);

/// When the region screen comes up, sends `Region::OpenCity` for the tile in [`OPEN`].
struct AppProbe;

impl Hooks for AppProbe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RegionOpened);
    }

    fn region_opened(&self, host: &mut dyn SimHost) {
        if let Some(tile) = *OPEN.lock().unwrap_or_else(PoisonError::into_inner) {
            host.command(Command::Region(RegionCommand::OpenCity { tile }));
        }
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(AppProbe) } }
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-app-commands-{}", std::process::id()));
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// Points the game at empty mod folders (runs in the child before the boot).
fn prepare_folders() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
    }
}

/// Replaces the mod host with one started for live play with the probe enabled and trusted.
fn restart_with_probe() -> Result<(), String> {
    let paths = paths();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), true);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Play,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

/// Frames at most `max` until `done` holds, each preceded by the mods' frame and the frame services, as the binary's
/// present tick runs them.
fn frames_with_mods_until(g: &Game, what: &str, max: u32, done: impl Fn(&Game) -> bool) -> Result<(), String> {
    for _ in 0..max {
        if done(g) {
            return Ok(());
        }
        av_mods::site::frame(0.033);
        avenue::mod_world::frame_services();
        g.frames(1);
    }
    if done(g) { Ok(()) } else { g.err(format!("timed out after {max} frames waiting for {what}")) }
}

/// Behaviour: a city founded, saved and left for the region screen is opened again by a mod's `Region::OpenCity` for
/// its tile: the city view comes up with that city, under its saved name.
/// Why: `OpenCity` is a mod launching a tile for the player; it must reach the app's own region and load the city's
/// save, not only be routed. It is live play only, so the run's thread is live while the mod asks.
#[test]
fn a_mods_open_city_opens_the_saved_city_of_its_tile() {
    child::before_boot(prepare_folders);
    child::run(concat!(module_path!(), "::a_mods_open_city_opens_the_saved_city_of_its_tile"), |g: &mut Game| {
        g.enter_new_city_named(CITY)?;
        g.k.save_city()?;
        g.to_region("Timbuktu")?;
        g.ensure(g.on_region_screen() && !g.in_city(), "not at the region screen after leaving the city")?;
        let tiles = g.region_tiles()?;
        let tile = tiles.iter().find(|t| t.established && t.name.as_deref() == Some(CITY)).ok_or_else(|| {
            format!("no founded tile named {CITY}: {:?}", tiles.iter().map(|t| t.name.clone()).collect::<Vec<_>>())
        })?;
        let at =
            [u32::try_from(tile.rx).map_err(|e| e.to_string())?, u32::try_from(tile.rz).map_err(|e| e.to_string())?];
        *OPEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);

        let live = framework::clock::deterministic_on_this_thread(false);
        restart_with_probe()?;
        g.ensure(av_mods::site::with_mods(|m| m.is_running(ID)) == Some(true), "the probe is not running")?;
        // The region screen tells the mods it is up when it is installed; the probe came after that.
        av_mods::site::region_opened();
        // The live-only check is made when the command is taken; the frames that carry it out run as the harness runs
        // every city load (deterministic, with the kernel's takeover at the end of the load).
        drop(live);
        frames_with_mods_until(g, "the city the mod opened", 300, Game::in_city)?;
        let log = av_mods::site::with_mods(|m| m.log_lines(ID).join(" | ")).unwrap_or_default();
        g.ensure(g.k.city_name().as_deref() == Some(CITY), format!("the city is {:?}; log: {log}", g.k.city_name()))?;
        g.pause();
        Ok(())
    });
}
