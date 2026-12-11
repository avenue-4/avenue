//! The Mods screen's model: rows, settings pages and edits.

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

use av_mods::{ModError, ModKind, ModStatus, RunState};
use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar, SettingKind, SettingSpec, SettingValue, SimHost};

const SETTLED: &str = manifest!("settled", "1.2.0", "authors = [\"Someone\"]\ndescription = \"Keeps a level\"\n");

struct Settled;

impl Hooks for Settled {
    fn register(&self, r: &mut dyn Registrar) {
        r.setting(SettingSpec { key: "level", label: "Level", kind: SettingKind::Int { default: 5, min: 0, max: 10 } });
        r.subscribe(Hook::SettingsChanged);
    }
    fn settings_changed(&self, host: &mut dyn SimHost) {
        host.log(&format!("level {:?}", host.setting("level")));
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Settled) } }
}

fn started(dir: &Path) -> Mods {
    start(dir, vec![Linked { locales: &[], manifest: SETTLED, entry }], &[("settled", "1.2.0")], Timing::Deterministic)
}

fn level(mods: &Mods) -> SettingValue {
    mods.settings_page("settled").expect("the page").controls[0].value.clone()
}

#[test]
fn a_row_carries_the_manifest_the_choices_and_the_status() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = started(dir.path());
    let rows = mods.rows();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.name, "settled");
    assert_eq!(row.version, "1.2.0");
    assert_eq!(row.authors, ["Someone"]);
    assert_eq!(row.description, "Keeps a level");
    assert_eq!(row.kind, ModKind::Native);
    assert!(row.enabled && row.trusted && row.has_settings);
    assert_eq!(row.status, ModStatus::Loaded(RunState::Running));
}

#[test]
fn the_page_of_a_declared_schema_has_its_control_at_the_default() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = started(dir.path());
    let page = mods.settings_page("settled").expect("the page");
    assert_eq!(page.controls.len(), 1);
    assert_eq!(page.controls[0].key, "level");
    assert_eq!(page.controls[0].label, "Level");
    assert_eq!(level(&mods), SettingValue::Int(5));
    assert!(matches!(mods.settings_page("nobody"), Err(ModError::UnknownMod(_))));
}

#[test]
fn an_edit_is_saved_read_by_the_mod_and_announced_to_it() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = started(dir.path());
    let world = World { population: 0 };
    mods.edit_setting(&world, "settled", "level", SettingValue::Int(7), &mut Vec::new()).expect("a good value");
    assert_eq!(level(&mods), SettingValue::Int(7));
    assert_eq!(mods.log_lines("settled"), ["level Some(Int(7))"]);
    let again = started(dir.path());
    assert_eq!(level(&again), SettingValue::Int(7));
    mods.reset_settings(&world, "settled", &mut Vec::new()).expect("the defaults");
    assert_eq!(level(&mods), SettingValue::Int(5));
}

#[test]
fn a_bad_value_is_a_setting_error_and_nothing_is_saved() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = started(dir.path());
    let world = World { population: 0 };
    let result = mods.edit_setting(&world, "settled", "level", SettingValue::Int(99), &mut Vec::new());
    assert!(matches!(result, Err(ModError::Setting { .. })));
    assert_eq!(level(&mods), SettingValue::Int(5));
    assert_eq!(mods.log_lines("settled"), [] as [&str; 0]);
    assert_eq!(level(&started(dir.path())), SettingValue::Int(5));
}
