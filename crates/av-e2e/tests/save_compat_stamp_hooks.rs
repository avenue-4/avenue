//! This contract runs only in Avenue: a city saved while a mod that answers a behaviour hook runs (without declaring
//! `breaks_original_saves`) is stamped with that mod, and the city is refused while the mod is not running.
//!
//! The mod is a native mod linked into a mod host that replaces the booted one, as a restart with that choice would.
//! The mod system exists only in Avenue; the original game has no mods, so there is no original to compare with.

use av_e2e::{Game, child};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use avenue_mod_api::{API, Flow, GrowthCandidateEvent, Hook, Hooks, NativeMod, Registrar, SimHost};

const ID: &str = "picky_hooks";
const VERSION: &str = "1.2.0";
const CITY: &str = "Hook Stamp City";
const MANIFEST: &str = "id = \"picky_hooks\"\nname = \"picky_hooks\"\nversion = \"1.2.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                        capabilities = [\"sim-write\"]\n[native]\nbuild = \"test\"\n";

/// Answers the growth-candidate hook and changes nothing: enough to be a behaviour-hook mod.
struct Picky;

impl Hooks for Picky {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::GrowthCandidate);
    }
    fn growth_candidate(&self, _host: &mut dyn SimHost, _e: &mut GrowthCandidateEvent) -> Flow {
        Flow::Continue
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Picky) } }
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-stamp-hooks-{}", std::process::id()));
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

/// Replaces the mod host with one started with `picky_hooks` on or off.
fn restart_with(enabled: bool) -> Result<(), String> {
    let paths = paths();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), enabled);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

fn running() -> bool {
    av_mods::site::with_mods(|m| m.is_running(ID)).unwrap_or(false)
}

/// Behaviour: a city saved while a mod that only answers a behaviour hook runs is refused when it is opened with that
/// mod off (the message names the mod and its version, no city is loaded), and opens, with no refusal left, when
/// the mod runs.
/// Why: port-only; such a mod changes how the city plays, so the save must not load half broken without it.
#[test]
fn a_city_saved_with_a_behaviour_hook_mod_opens_only_with_it() {
    child::before_boot(prepare_folders);
    child::run(
        concat!(module_path!(), "::a_city_saved_with_a_behaviour_hook_mod_opens_only_with_it"),
        |g: &mut Game| -> Result<(), String> {
            restart_with(true)?;
            g.ensure(running(), "the hook mod is not running after the restart")?;
            g.enter_new_city_named(CITY)?;
            let name = g.k.city_name().ok_or("no city name")?;
            g.pause();
            g.k.save_city()?;
            g.k.quit_city()?;

            restart_with(false)?;
            g.ensure(!running(), "the hook mod still runs after the restart without it")?;
            let launched = g.k.launch_city(&name, 3, false);
            g.frames(30);
            g.ensure(launched.is_err(), "the stamped city was launched without its mod")?;
            g.ensure(g.on_region_screen() && !g.in_city(), "the region screen is gone after the refused open")?;
            let why = avenue::mod_save::load_refusal();
            g.ensure(why.is_some(), "no refusal message was recorded")?;
            let why = why.unwrap_or_default();
            g.ensure(why.contains(&format!("'{ID}' {VERSION}")), format!("the message does not name the mod: {why}"))?;

            restart_with(true)?;
            g.ensure(running(), "the hook mod is not running after the restart with it")?;
            g.reload_city(&name)?;
            g.ensure(g.in_city(), "the city did not open with its mod")?;
            g.ensure(avenue::mod_save::load_refusal().is_none(), "a refusal is left over after a good open")?;
            Ok(())
        },
    );
}
