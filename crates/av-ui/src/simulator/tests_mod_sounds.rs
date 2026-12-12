//! A running mod's `Audio::SuppressSounds` reaches the sound filter the simulator installs for the sound manager
//! ([`mod_silences`]): the listed id is silent, the others still play, and an empty list gives the sound back.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline, site};
use avenue_mod_api::{
    API, AudioCommand, Command, Date, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, SimHost, SoundScope,
};

use super::*;

const SILENCER: &str = "id = \"silencer\"\nname = \"Silencer\"\nversion = \"0.1.0\"\napi = \"1.0\"\n\
                        kind = \"native\"\ncapabilities = [\"audio\"]\n[native]\nbuild = \"test\"\n";

/// The demolition sound the mod silences, and one it leaves alone.
const SILENCED: u32 = 0x0a3e_1007;
const OTHER: u32 = 0x0a3e_1008;

/// At its first month silences [`SILENCED`] while demolishing; at every later month gives it back.
struct Silencer;

impl Hooks for Silencer {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, e: &mut MonthEvent) {
        let ids = if e.date.day_number == 0 { vec![SILENCED] } else { Vec::new() };
        host.command(Command::Audio(AudioCommand::SuppressSounds { ids, scope: SoundScope::Demolition }));
    }
}

fn silencer() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Silencer) } }
}

/// A world with nothing in it: the command is kept by the runtime, not carried out in the city.
struct NoWorld;

impl WorldView for NoWorld {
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
        (0, 0)
    }
    fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

fn load(dir: &Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("Mods"), settings_dir: dir.join("Settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("silencer").expect("a valid id"), true);
    choices.set_trusted("silencer@0.1.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: SILENCER, entry: silencer }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// A month with day number `day_number` reaches the running mods.
fn month(day_number: u32) {
    site::with_session(|mods, world, out| {
        mods.month(world, &mut MonthEvent { date: Date { day_number, ..Date::default() } }, out);
    })
    .expect("a session is installed");
}

/// Behaviour: with no mod every sound plays; once a running mod suppresses a demolition sound, the simulator's sound
/// filter silences that id and no other; the mod's empty list gives it back, and so does the mod going away.
/// Why: the sound manager asks this filter for every new sound (`set_sound_filter` at `Simulator::init`); the
/// command must reach it, and a silenced sound must never outlive the mod.
#[test]
fn a_mods_suppressed_sound_is_silenced_until_it_gives_it_back() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    site::uninstall();
    assert!(!mod_silences(SILENCED), "no mod: every sound plays");
    let dir = tempfile::tempdir().expect("a temp folder");
    site::install(site::Session { mods: load(dir.path()), world: Box::new(NoWorld) });
    assert!(!mod_silences(SILENCED), "nothing suppressed yet");

    month(0);
    assert!(mod_silences(SILENCED), "the mod's sound is silenced");
    assert!(!mod_silences(OTHER), "another sound still plays");

    month(1);
    assert!(!mod_silences(SILENCED), "the empty list gives it back");

    month(0);
    assert!(mod_silences(SILENCED));
    site::uninstall();
    assert!(!mod_silences(SILENCED), "the mod went away");
}
