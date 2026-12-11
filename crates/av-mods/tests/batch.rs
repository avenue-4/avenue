//! Batched notices through `Mods::load`: a guest that does not ask for batches (a v1 guest) gets every notice at
//! once, one call each, and each call's log line lands in the mod's log in order. The gathering itself is covered
//! next to the mailbox (`runtime::batch`), where a test can set a guest's batching.

use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{ChoiceStore, Choices, LoadOptions, ModId, ModPaths, ModStatus, Mods, RunState, Timing, run_inline};
use avenue_mod_api::{CellXZ, CommuteTripEvent, Date, Flow, LotConfigId, PlaceLotEvent, TickEvent, ZoneType};
use zip::write::SimpleFileOptions;

use crate::support::Bare as World;

/// Packs `abi2_batch.wat` as a v1 guest (its ABI constant replaced by 1) under the id `batch` and loads it.
fn load_v1(dir: &Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let text = std::fs::read_to_string("tests/fixtures/abi2_batch.wat").expect("the fixture");
    let marker = "i32.const 0x10002 ;; the abi";
    assert!(text.contains(marker), "the fixture keeps its marked ABI constant");
    let code = wat::parse_str(text.replace(marker, "i32.const 1")).expect("valid text");
    let manifest = "id = \"batch\"\nname = \"batch\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
                    capabilities = [\"traffic\", \"sim-read\"]\n";
    let file = std::fs::File::create(paths.mods_dir.join(format!("batch.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("batch").expect("a valid id"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn trip(n: i32) -> CommuteTripEvent {
    CommuteTripEvent {
        origin: CellXZ { x: n, z: 0 },
        destination: CellXZ { x: 0, z: n },
        found: false,
        route: Vec::new(),
        modes: Vec::new(),
        commuters: 1,
        cost: 0.0,
    }
}

/// The hook of each of the guest's log lines, in order.
fn hooks_seen(mods: &Mods) -> Vec<u32> {
    mods.log_lines("batch")
        .iter()
        .filter_map(|line| line.split(' ').next())
        .filter_map(|hex| u32::from_str_radix(hex, 16).ok())
        .collect()
}

/// Behaviour: a loaded v1 guest gets each of N `CommuteTrip` notices at once, one call each, with no batch and
/// nothing left for the next tick.
#[test]
fn a_v1_guest_gets_every_notice_immediately() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_v1(dir.path());
    assert_eq!(mods.rows().into_iter().next().expect("one row").status, ModStatus::Loaded(RunState::Running));
    let mut out = Vec::new();
    for n in 0..5 {
        mods.commute_trip(&World, &mut trip(n), &mut out);
        assert_eq!(hooks_seen(&mods).len(), usize::try_from(n + 1).expect("small"), "delivered at once");
    }
    assert_eq!(hooks_seen(&mods), vec![4; 5]);
    assert_eq!(mods.stats("batch").expect("loaded").calls, 5);
    mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    assert_eq!(mods.stats("batch").expect("loaded").calls, 5, "nothing waited for the tick");
}

/// Behaviour: a v1 guest's notices and immediate hooks reach it in the order they happened.
#[test]
fn a_v1_guest_sees_notices_and_answers_in_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_v1(dir.path());
    let mut out = Vec::new();
    mods.commute_trip(&World, &mut trip(1), &mut out);
    let mut place = PlaceLotEvent { lot: LotConfigId(1), cell: CellXZ { x: 0, z: 0 }, zone: ZoneType(1) };
    assert_eq!(mods.place_lot(&World, &mut place, &mut out), Flow::Continue);
    mods.commute_trip(&World, &mut trip(2), &mut out);
    assert_eq!(hooks_seen(&mods), vec![4, 9, 4]);
}
