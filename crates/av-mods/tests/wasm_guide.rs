//! The guide's mod (`tests/fixtures/founders-fund`, the `lib.rs` of the "make a mod" page) built for wasm, packed
//! and run through `Mods::load`.

use std::io::Write;
use std::path::Path;
use std::process::Command as Process;

use av_mods::Order;
use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{ChoiceStore, Choices, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{CellXZ, Date, Money, MonthEvent, ObjRef, ZoneType};
use avenue_mod_api::{Command, EconomyCommand};

/// The commands of the orders a call queued, in order.
fn commands(orders: &[Order]) -> Vec<Command> {
    orders.iter().map(|order| order.command.clone()).collect()
}

const MANIFEST: &str = "id = \"founders-fund\"\nname = \"Founders Fund\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n";

/// A city with a fixed population.
struct City {
    population: u32,
}

impl WorldView for City {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        self.population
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

fn build_guide(target: &Path) -> Vec<u8> {
    let manifest = "tests/fixtures/founders-fund/Cargo.toml";
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = Process::new(cargo)
        .args(["build", "--release", "--target", "wasm32-unknown-unknown", "--manifest-path", manifest])
        .env("CARGO_TARGET_DIR", target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the guide's mod builds");
    std::fs::read(target.join("wasm32-unknown-unknown/release/founders_fund.wasm")).expect("the wasm file is there")
}

fn pack(path: &Path, code: &[u8]) {
    let file = std::fs::File::create(path).expect("the package file is made");
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(MANIFEST_FILE, options).expect("the manifest entry starts");
    zip.write_all(MANIFEST.as_bytes()).expect("the manifest is written");
    zip.start_file(WASM_FILE, options).expect("the code entry starts");
    zip.write_all(code).expect("the code is written");
    zip.finish().expect("the package is closed");
}

#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn the_guides_mod_pays_a_grant_for_new_residents() {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let (mods_dir, settings_dir) = (folder.path().join("mods"), folder.path().join("settings"));
    std::fs::create_dir_all(&mods_dir).expect("the mods folder");
    std::fs::create_dir_all(&settings_dir).expect("the settings folder");
    let code = build_guide(&folder.path().join("target"));
    pack(&mods_dir.join(format!("founders-fund.{PACKAGE_EXTENSION}")), &code);
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("founders-fund").expect("a valid id"), true);
    ChoiceStore::in_folder(&settings_dir).save(&choices).expect("the choices are saved");

    let mut mods = Mods::load(LoadOptions {
        paths: Some(ModPaths { mods_dir, settings_dir }),
        linked: Vec::new(),
        build: String::new(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    assert!(mods.problems().is_empty(), "no problem loading: {:?}", mods.problems());
    let mut out = Vec::new();
    let mut event = MonthEvent { date: Date::default() };
    // The first month only records the population; the second pays 50 for the 1,000 gained.
    mods.month(&City { population: 1000 }, &mut event, &mut out);
    assert!(out.is_empty(), "{out:?}");
    mods.month(&City { population: 2000 }, &mut event, &mut out);
    assert_eq!(commands(&out), vec![Command::Economy(EconomyCommand::Deposit(Money(50)))]);
    assert_eq!(mods.log_lines("founders-fund"), vec!["grant for 1000 new residents"]);
}
