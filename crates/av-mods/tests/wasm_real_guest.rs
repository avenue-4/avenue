//! The compiled Monthly Report guest (`examples/mods/monthly_report`, wasm32-unknown-unknown, release) through `Mods::load`:
//! packed as a package, its settings read from the player's file, one simulated month, one logged line.
//! Skipped with a note when the wasm is not built, so `cargo test` stays green without the wasm32 target.

use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{LoadOptions, ModId, ModPaths, ModStatus, Mods, RunState, Timing, WorldView, run_inline};
use avenue_mod_api::{CellXZ, Date, Money, MonthEvent, ObjRef, ZoneType};
use zip::write::SimpleFileOptions;

struct City;

impl WorldView for City {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(50_000)
    }
    fn residential_population(&self) -> u32 {
        1_234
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
fn compiled_rust_monthly_report_wasm_runs_in_host() {
    // The guest is built into the cargo target directory: `CARGO_TARGET_DIR` when set, else the
    // workspace's `target/` (two levels above this package).
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| Path::new("../../target").to_path_buf(), std::path::PathBuf::from);
    let wasm = target.join("wasm32-unknown-unknown/release/monthly_report.wasm");
    if !wasm.exists() {
        // Under AVENUE_NO_SKIP (the merge gate) a missing guest fails: a skip would pass with nothing run.
        let gated = std::env::var("AVENUE_NO_SKIP").is_ok_and(|v| !v.is_empty() && v != "0");
        assert!(
            !gated,
            "{} is not built for wasm32-unknown-unknown and AVENUE_NO_SKIP is set: a skip would pass it",
            wasm.display()
        );
        eprintln!("skipped: {} is not built for wasm32-unknown-unknown", wasm.display());
        return;
    }
    let code = std::fs::read(wasm).expect("the built wasm is readable");

    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("Settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");

    // The package: a wasm manifest, then the guest.
    let manifest = "id = \"monthly_report\"\nname = \"Monthly Report\"\nversion = \"0.1.0\"\n\
                    authors = [\"sc4port\"]\ndescription = \"WASM test\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n";
    let file =
        std::fs::File::create(paths.mods_dir.join(format!("monthly_report.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");

    // The player's choices: enabled and trusted at this version. The custom prefix is the mod's
    // `prefix` setting (src/lib.rs, `Hooks::register`).
    std::fs::write(
        paths.settings_dir.join("choices.toml"),
        "enabled = [\"monthly_report\"]\ntrusted = [\"monthly_report@0.1.0\"]\n",
    )
    .expect("choices are written");
    std::fs::write(paths.settings_dir.join("monthly_report.toml"), "prefix = \"Report\"\n")
        .expect("settings are written");

    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });

    let id = ModId::new("monthly_report").expect("a valid id");
    assert!(mods.load_order().contains(&id), "the mod is in the load order");
    let row = mods.rows().into_iter().find(|row| row.id == id).expect("the mod has a row");
    assert_eq!(row.status, ModStatus::Loaded(RunState::Running));
    assert!(row.has_settings, "the guest declared its settings page");

    // One month, as the simulator fires it (day number 32, February 2000; month is 0-based).
    mods.month(&City, &mut MonthEvent { date: Date { day_number: 32, day: 1, month: 2, year: 2000 } }, &mut Vec::new());

    // Settings `prefix` = "Report", style 0 (short), every 1: "{prefix} {month}/{year}".
    assert_eq!(mods.log_lines("monthly_report"), vec!["Report 2/2000"]);
}
