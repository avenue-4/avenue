//! Wasm mods through `Mods::load`: a guest packed from a text fixture is loaded, called, and cut.

use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{
    CUT_LIMIT, CUT_WINDOW_TICKS, ChoiceStore, Choices, Disabled, LoadOptions, ModId, ModPaths, ModStatus, Mods,
    RunState, Timing, WorldView, run_inline,
};
use avenue_mod_api::{CellXZ, Date, Money, MonthEvent, ObjRef, TickEvent, ZoneType};
use zip::write::SimpleFileOptions;

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
    }
    fn residential_population(&self) -> u32 {
        0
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

/// Packs the text fixture `name` as the wasm mod `id` in a fresh mods folder and loads it, enabled.
fn load(dir: &Path, id: &str, name: &str) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let code = wat::parse_file(format!("tests/fixtures/{name}.wat")).expect("valid text");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n"
    );
    let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(id).expect("a valid id"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn status(mods: &Mods) -> ModStatus {
    mods.rows().into_iter().next().expect("one row").status
}

#[test]
fn a_wasm_mod_loads_from_its_package_and_is_called_through_a_site() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), "echo", "echo");
    assert_eq!(status(&mods), ModStatus::Loaded(RunState::Running));
    assert!(mods.wants(avenue_mod_api::Hook::Month));
    assert!(!mods.wants(avenue_mod_api::Hook::Tick));
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut Vec::new());
    let stats = mods.stats("echo").expect("the mod loaded");
    assert_eq!(stats.calls, 1);
    assert_eq!(stats.cuts, 0);
}

/// A cut call is void and the instance is rebuilt; only `CUT_LIMIT` cuts inside `CUT_WINDOW_TICKS` ticks switch
/// the mod off (one or two stray cuts, e.g. a slow first call, no longer end the mod's session).
#[test]
fn the_cut_that_reaches_the_limit_in_the_window_disables_the_mod() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), "spin", "spin");
    // A step long enough that a cut call is not also an overrun of the default share: this test is about cuts.
    let tick = |mods: &mut Mods| {
        mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, 10_000.0, &mut Vec::new());
    };
    for cut in 1..CUT_LIMIT {
        tick(&mut mods);
        assert_eq!(mods.stats("spin").expect("loaded").cuts, u32::try_from(cut).expect("small"));
        assert_eq!(status(&mods), ModStatus::Loaded(RunState::Running), "rebuilt after cut {cut}");
    }
    tick(&mut mods);
    assert_eq!(
        status(&mods),
        ModStatus::Loaded(RunState::Disabled(Disabled::TooManyCuts { cuts: CUT_LIMIT, ticks: CUT_WINDOW_TICKS }))
    );
}
