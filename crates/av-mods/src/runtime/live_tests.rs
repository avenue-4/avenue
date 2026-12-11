//! Live unload, enable, disable and reload, seen from inside the host: the budget, the slots, the jobs, the Parts and
//! the saved state stay flat across 50 cycles, and a reload that fails leaves the running instance serving its hooks.
//! This exists only in Avenue, since the original game has no mods; the rules are in `runtime/live.rs`.

use std::io::Write;
use std::path::Path;

use avenue_mod_api::{
    API, CellXZ, Date, Hook, Hooks, LotConfigId, LotPart, Money, MonthEvent, NativeMod, ObjRef, Registrar, SystemSpec,
    TickEvent, ZoneType,
};
use zip::write::SimpleFileOptions;

use super::attachments::HolderTag;
use super::limits::{Timing, run_inline};
use super::live::ModControl;
use super::mods::{LoadOptions, Mods};
use super::state::RunState;
use crate::choices::{ChoiceStore, Choices};
use crate::discovery::Linked;
use crate::error::ModError;
use crate::id::ModId;
use crate::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use crate::paths::ModPaths;
use crate::screen::ModStatus;
use crate::wasm::{cached_loads, jit_compiles};
use crate::world::WorldView;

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
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

/// A guest that asks for 1% of a tick and listens to `Month`, `Enabled` and `Disabling` (wire ids 2, 21, 22); every
/// call answers nothing.
const LIFECYCLE: &str = r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "share" (func $share (param f32)))
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register")
    (call $subscribe (i32.const 2))
    (call $subscribe (i32.const 21))
    (call $subscribe (i32.const 22))
    (call $share (f32.const 0.01)))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#;

/// The same guest asking for 6% of a tick: more than `SHARE_CAP` alone.
fn greedy() -> String {
    LIFECYCLE.replace("f32.const 0.01", "f32.const 0.06")
}

fn paths(dir: &Path) -> ModPaths {
    ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") }
}

/// Writes the package of the wasm mod `id` with `code` as its module (replacing any earlier one).
fn pack(dir: &Path, id: &str, code: &[u8]) {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n"
    );
    let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

fn wasm(text: &str) -> Vec<u8> {
    wat::parse_str(text).expect("valid text")
}

/// A native mod with 2% of a tick that listens to `Tick` only (so it never answers a `Month`), adds one system and
/// attaches one lot Part.
struct Anchor;

struct Watch;

impl LotPart for Watch {}

impl Hooks for Anchor {
    fn register(&self, r: &mut dyn Registrar) {
        r.share(0.02);
        r.subscribe(Hook::Tick);
        r.system(SystemSpec { name: "census", replaces: None });
        r.lot_part(LotConfigId(7), Box::new(Watch));
    }
}

fn anchor() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Anchor) } }
}

const ANCHOR: &str = "id = \"anchor\"\nname = \"anchor\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[native]\nbuild = \"test\"\n";

/// Loads with the given mods enabled (and trusted) and a fresh city open.
fn start(dir: &Path, enabled: &[&str]) -> Mods {
    start_in(dir, enabled, Timing::Deterministic)
}

/// Loads like [`start`] with the given timing.
fn start_in(dir: &Path, enabled: &[&str], timing: Timing) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for id in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: ANCHOR, entry: anchor }],
        build: "test".to_owned(),
        timing,
        spawn: run_inline(),
    });
    mods.city_opened(Vec::new());
    mods
}

/// Gives the mod a record and moves its generator, so a lost state shows.
fn mark(mods: &mut Mods, id: &str) -> (Vec<u8>, [u32; 2]) {
    let key = mods.key_of(id).expect("loaded");
    let loaded = mods.loaded.get_mut(key).expect("loaded");
    loaded.store.set("note", HolderTag::City, 0, b"kept".to_vec()).expect("within the caps");
    for _ in 0..3 {
        loaded.generator.draw();
    }
    (b"kept".to_vec(), loaded.generator.state())
}

/// The record and the generator state of the mod.
fn state(mods: &Mods, id: &str) -> (Option<Vec<u8>>, [u32; 2]) {
    let key = mods.key_of(id).expect("loaded");
    let loaded = mods.loaded.get(key).expect("loaded");
    (loaded.store.get("note", HolderTag::City, 0).map(<[u8]>::to_vec), loaded.generator.state())
}

fn month(mods: &mut Mods) {
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut Vec::new());
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("a row").status
}

#[test]
fn fifty_live_disable_enable_cycles_keep_budget_slots_and_state_flat() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start(dir.path(), &["anchor", "life"]);
    assert_eq!(mods.load_order().iter().map(ModId::as_str).collect::<Vec<_>>(), ["anchor", "life"]);
    let full = mods.admitted_share();
    assert!((full - 0.03).abs() < 1e-6, "{full}");
    let (record, generator) = mark(&mut mods, "life");
    let slots = mods.slot_count();
    for cycle in 0..50 {
        mods.disable_live_in(&World, "life", &mut Vec::new()).expect("disabled");
        assert_eq!(mods.key_of("life"), None, "cycle {cycle}");
        assert!((mods.admitted_share() - 0.02).abs() < 1e-6, "cycle {cycle}: the share is given back");
        assert!(!mods.wants(Hook::Month), "cycle {cycle}");
        assert!(mods.has_running(), "the anchor still runs");
        assert_eq!(status(&mods, "life"), ModStatus::Off);
        let key = mods.enable_live_in(&World, "life", &mut Vec::new()).expect("enabled");
        assert_eq!(mods.admitted_share(), full, "cycle {cycle}: flat");
        assert_eq!(mods.slot_count(), slots, "cycle {cycle}: the freed slot is reused");
        assert_eq!(mods.loaded.len(), 2, "cycle {cycle}");
        assert_eq!(mods.order.len(), 2, "cycle {cycle}");
        assert_eq!(mods.session.budget.holders(), 2, "cycle {cycle}");
        assert_eq!(mods.parked.len(), 0, "cycle {cycle}: the parked state went back to the mod");
        assert_eq!(state(&mods, "life"), (Some(record.clone()), generator), "cycle {cycle}: attachments and RNG kept");
        assert_eq!(mods.load_order().iter().map(ModId::as_str).collect::<Vec<_>>(), ["anchor", "life"]);
        assert!(mods.wants(Hook::Month));
        assert_eq!(key.generation(), u32::try_from(cycle + 1).expect("small"));
        month(&mut mods);
        assert_eq!(status(&mods, "life"), ModStatus::Loaded(RunState::Running));
    }
    assert_eq!(mods.queued_jobs(), 0);
    assert!(!mods.needs_restart(), "the live changes are applied and saved");
    assert!(ChoiceStore::in_folder(&paths(dir.path()).settings_dir).load().expect("readable").is_enabled("life"));
}

#[test]
fn fifty_live_reloads_keep_budget_slots_state_and_counters_flat() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start(dir.path(), &["life"]);
    let (record, generator) = mark(&mut mods, "life");
    let first = mods.key_of("life").expect("loaded");
    let share = mods.admitted_share();
    for cycle in 1..=50u32 {
        let before = mods.stats("life").expect("loaded").calls;
        let key = mods.reload_live_in(&World, "life", &mut Vec::new()).expect("reloaded");
        assert_ne!(key, first);
        assert_eq!(key.slot(), first.slot(), "cycle {cycle}: the slot is reused");
        assert_eq!(key.generation(), cycle);
        assert!(mods.loaded.get(first).is_none(), "the old key reaches nothing");
        assert_eq!(mods.admitted_share(), share, "cycle {cycle}: flat");
        assert_eq!((mods.slot_count(), mods.loaded.len(), mods.session.budget.holders()), (1, 1, 1), "cycle {cycle}");
        assert_eq!(state(&mods, "life"), (Some(record.clone()), generator), "cycle {cycle}");
        // `Disabling` on the old load, then `Enabled` on the new one, both counted on the carried counters.
        assert_eq!(mods.stats("life").expect("loaded").calls, before + 2, "cycle {cycle}");
        month(&mut mods);
        assert_eq!(mods.stats("life").expect("loaded").calls, before + 3, "cycle {cycle}: it serves its hooks");
    }
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.warnings().len(), 0);
}

#[test]
fn a_reload_to_corrupt_or_invalid_code_keeps_the_old_instance_serving() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start(dir.path(), &["life"]);
    let (record, generator) = mark(&mut mods, "life");
    let key = mods.key_of("life").expect("loaded");
    let share = mods.admitted_share();
    let no_call = std::fs::read_to_string("tests/fixtures/no_call.wat").expect("the fixture");
    let bad: [(&str, Vec<u8>); 3] = [
        ("corrupt bytes", b"\0asm\x01\0\0\0garbage".to_vec()),
        ("no mod_call export", wasm(&no_call)),
        ("a share over the cap", wasm(&greedy())),
    ];
    for (what, code) in bad {
        pack(dir.path(), "life", &code);
        let calls = mods.stats("life").expect("loaded").calls;
        let error = mods.reload_live_in(&World, "life", &mut Vec::new()).expect_err(what);
        assert!(matches!(error, ModError::Live { .. } | ModError::Package { .. }), "{what}: {error}");
        assert_eq!(mods.key_of("life"), Some(key), "{what}: the running load is untouched");
        assert_eq!(status(&mods, "life"), ModStatus::Loaded(RunState::Running), "{what}");
        assert_eq!(mods.admitted_share(), share, "{what}");
        assert_eq!(state(&mods, "life"), (Some(record.clone()), generator), "{what}");
        month(&mut mods);
        assert_eq!(mods.stats("life").expect("loaded").calls, calls + 1, "{what}: still serving Month");
        assert!(mods.log_lines("life").last().is_some_and(|line| line.contains("reload failed")), "{what}");
    }
    assert_eq!(mods.problems().iter().filter(|p| matches!(p, ModError::Live { .. })).count(), 3);
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let fresh = mods.reload_live_in(&World, "life", &mut Vec::new()).expect("good code reloads");
    assert_ne!(fresh, key);
    assert_eq!(state(&mods, "life"), (Some(record), generator));
}

#[test]
fn unload_drops_jobs_parts_systems_and_share_in_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start(dir.path(), &["anchor", "life"]);
    mods.bind_systems(&[]);
    let anchor = mods.key_of("anchor").expect("loaded");
    assert_eq!(mods.parts.count_of(anchor), 1);
    assert_eq!(mods.systems.iter().filter(|system| system.owner == anchor).count(), 1);
    let mut out = Vec::new();
    mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    let unloaded = mods.unload(anchor, &World, &mut out).expect("loaded");
    assert!(unloaded.state.is_some());
    assert_eq!(mods.parts.count_of(anchor), 0);
    assert!(mods.systems.iter().all(|system| system.owner != anchor));
    assert!((mods.admitted_share() - 0.01).abs() < 1e-6);
    assert!(mods.unload(anchor, &World, &mut out).is_none(), "a dead key unloads nothing");
    assert!(mods.take_live_changed());
    assert!(!mods.wants(Hook::Tick));
    assert!(mods.wants(Hook::Month));
}

/// The guest of [`LIFECYCLE`] asking for 2% of a tick: new code a live change must pick up.
fn grown() -> Vec<u8> {
    wasm(&LIFECYCLE.replace("f32.const 0.01", "f32.const 0.02"))
}

/// Sends `control` from another thread, as the launcher's file watch does, and waits until the send returns.
fn send_from_another_thread(mods: &Mods, control: ModControl) {
    let sender = mods.control();
    std::thread::spawn(move || assert!(sender.send(control), "the host is alive")).join().expect("the sender ends");
}

/// Applies the queue on this thread (the game's) and checks that it only loaded compiled code, then that the new
/// code runs.
fn apply_without_compiling(mods: &mut Mods) {
    let (compiled, loaded) = (jit_compiles(), cached_loads());
    assert_eq!(mods.drain_control_in(&World, &mut Vec::new()), 1);
    assert_eq!(jit_compiles(), compiled, "the game thread compiled the mod");
    assert_eq!(cached_loads(), loaded + 1, "the game thread loads the code compiled ahead");
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert!((mods.admitted_share() - 0.02).abs() < 1e-6, "the new code runs: {}", mods.admitted_share());
    month(mods);
    assert_eq!(status(mods, "life"), ModStatus::Loaded(RunState::Running));
}

/// Behaviour: a live reload asked from another thread is compiled on that thread, so applying it on the game thread
/// only loads the compiled code. Why: compiling a real mod takes about 100 ms, a visible stall of the running game.
#[test]
fn live_reload_compiles_off_the_game_thread() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start_in(dir.path(), &["life"], Timing::Play);
    pack(dir.path(), "life", &grown());
    send_from_another_thread(&mods, ModControl::Reload("life".to_owned()));
    apply_without_compiling(&mut mods);
}

/// Behaviour: a live enable asked from another thread is compiled on that thread too. Why: as for a reload, the
/// compile would stall the running game.
#[test]
fn live_enable_compiles_off_the_game_thread() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start_in(dir.path(), &["life"], Timing::Play);
    mods.disable_live_in(&World, "life", &mut Vec::new()).expect("disabled");
    pack(dir.path(), "life", &grown());
    send_from_another_thread(&mods, ModControl::Enable("life".to_owned()));
    apply_without_compiling(&mut mods);
}

/// Behaviour: an enable and a disable sent in that order leave the mod off, though the enable is compiled before it
/// is queued. Why: the requests must apply in the order the player gave them.
#[test]
fn compiling_ahead_keeps_the_request_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start_in(dir.path(), &["life"], Timing::Play);
    mods.disable_live_in(&World, "life", &mut Vec::new()).expect("disabled");
    let sender = mods.control();
    std::thread::spawn(move || {
        assert!(sender.send(ModControl::Enable("life".to_owned())));
        assert!(sender.send(ModControl::Disable("life".to_owned())));
    })
    .join()
    .expect("the sender ends");
    assert_eq!(mods.drain_control_in(&World, &mut Vec::new()), 2);
    assert_eq!(mods.key_of("life"), None);
    assert_eq!(status(&mods, "life"), ModStatus::Off);
}

/// Behaviour: a deterministic run neither compiles ahead nor makes the compile cache's folder. Why: such a run must
/// repeat exactly and leave no trace of a cache.
#[test]
fn a_deterministic_host_does_not_compile_ahead() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let mut mods = start(dir.path(), &["life"]);
    pack(dir.path(), "life", &grown());
    send_from_another_thread(&mods, ModControl::Reload("life".to_owned()));
    let (compiled, loaded) = (jit_compiles(), cached_loads());
    assert_eq!(mods.drain_control_in(&World, &mut Vec::new()), 1);
    assert_eq!((jit_compiles(), cached_loads()), (compiled + 1, loaded), "compiled on the game thread, as before");
    assert!((mods.admitted_share() - 0.02).abs() < 1e-6, "the new code runs: {}", mods.admitted_share());
    assert!(!dir.path().join("ModCache").exists(), "no cache folder");
}

/// Behaviour: in play, the first boot of a wasm mod compiles it into the cache and the next boot of the same code
/// loads it from there, compiling nothing; a deterministic boot neither reads nor makes the cache. Why: compiling a
/// real mod takes about 100 ms per mod on every launch, a stall the cache removes after the first one.
#[test]
fn a_second_play_boot_loads_from_the_cache() {
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "life", &wasm(LIFECYCLE));
    let (compiled, loaded) = (jit_compiles(), cached_loads());
    drop(start_in(dir.path(), &["life"], Timing::Play));
    assert_eq!((jit_compiles(), cached_loads()), (compiled + 1, loaded), "the first boot compiles");
    let mods = start_in(dir.path(), &["life"], Timing::Play);
    assert_eq!(jit_compiles(), compiled + 1, "the second boot compiled again");
    assert_eq!(cached_loads(), loaded + 1, "the second boot loads from the cache");
    assert_eq!(status(&mods, "life"), ModStatus::Loaded(RunState::Running));

    let deterministic = tempfile::tempdir().expect("a temp folder");
    pack(deterministic.path(), "life", &wasm(LIFECYCLE));
    let (compiled, loaded) = (jit_compiles(), cached_loads());
    drop(start(deterministic.path(), &["life"]));
    drop(start(deterministic.path(), &["life"]));
    assert_eq!((jit_compiles(), cached_loads()), (compiled + 2, loaded), "a deterministic boot always compiles");
    assert!(!deterministic.path().join("ModCache").exists(), "no cache folder");
}

/// A guest that declares the decision sites `PortStageSwap` and `GrowthSideBonus` (the set's bits at offset 0) and
/// answers them with `BODY`, which sees `$current` and `$a0`.
const DECIDER: &str = r#"(module
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "\03\00\00\00\00\00\00\00")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register") (call $declare (i32.const 5) (i32.const 0) (i32.const 8)))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32))
  (func (export "avenue_decide") (param $site i32) (param $a0 i64) (param i64 i64 i64) (param $current i64) (result i64)
    BODY))"#;

fn decider(body: &str) -> Vec<u8> {
    wasm(&DECIDER.replace("BODY", body))
}

/// Behaviour: every running mod that declared a site changes the answer in load order, each seeing the answer of the
/// one before; a site nobody declared returns the game's answer untouched. Why: a decision is a chain of edits on
/// the game's own answer, so the order must be the load order every other site uses.
#[test]
fn decisions_fold_through_the_deciders_in_load_order() {
    use avenue_mod_api::DecisionSite;
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "double", &decider("(i64.mul (local.get $current) (i64.const 2))"));
    pack(dir.path(), "plus", &decider("(i64.add (local.get $current) (local.get $a0))"));
    let mut mods = start(dir.path(), &["double", "plus"]);
    assert_eq!(mods.decision_mask(), 0b11, "the sites the two mods declared");

    let first = |mods: &Mods| {
        let (double, plus) = (mods.key_of("double").expect("loaded"), mods.key_of("plus").expect("loaded"));
        let at = |key| mods.order.iter().position(|k| *k == key).expect("in the order");
        at(double) < at(plus)
    };
    let expected = if first(&mods) { 5 * 2 + 3 } else { (5 + 3) * 2 };
    assert_eq!(mods.decide(DecisionSite::GrowthSideBonus, [3, 0, 0, 0], 5), expected);
    assert_eq!(mods.decide(DecisionSite::ThumbnailRowEnd, [3, 0, 0, 0], 5), 5, "a site nobody declared");
}

/// Behaviour: a decider that traps leaves the answer it was given, is switched off, and its sites leave the mask.
/// Why: a broken mod must not change the game's answer, and a switched-off mod must not be asked again.
#[test]
fn a_trapping_decider_returns_current_and_is_disabled() {
    use avenue_mod_api::DecisionSite;
    let dir = tempfile::tempdir().expect("a temp folder");
    pack(dir.path(), "broken", &decider("(unreachable)"));
    let mut mods = start(dir.path(), &["broken"]);
    assert_eq!(status(&mods, "broken"), ModStatus::Loaded(RunState::Running));
    assert_eq!(mods.decision_mask(), 0b11);

    assert_eq!(mods.decide(DecisionSite::PortStageSwap, [1, 2, 3, 4], 7), 7, "the game's answer is kept");
    assert!(
        matches!(
            status(&mods, "broken"),
            ModStatus::Loaded(RunState::Disabled(super::state::Disabled::DecideFailed(_)))
        ),
        "switched off: {:?}",
        status(&mods, "broken")
    );
    assert_eq!(mods.decision_mask(), 0, "no running mod answers a site");
    assert_eq!(mods.decide(DecisionSite::PortStageSwap, [1, 2, 3, 4], 9), 9);
}

/// Behaviour: a mod whose manifest says `[runtime] deterministic = "skip"` is left out of a deterministic run,
/// skipped with that reason, and boots as usual in play. Why: its effects are cosmetic, so replays and scenarios
/// must run as if it were absent.
#[test]
fn a_deterministic_skip_mod_is_left_out_of_deterministic_runs() {
    use super::mods::{BootContext, boot};
    use crate::discovery::{Available, Source};
    use crate::manifest::{DeterministicMode, Manifest};
    use crate::order::SkipReason;
    let text = "id = \"glow\"\nname = \"glow\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"content\"\n\
                [runtime]\ndeterministic = \"skip\"\n";
    let manifest = Manifest::parse_served(text, avenue_mod_api::ApiLine::new(1, 1)).expect("valid");
    assert_eq!(manifest.deterministic, DeterministicMode::Skip);
    let available = Available { manifest, source: Source::Linked(0) };
    let booted = |timing| {
        let (mut engine, mut problems) = (None, Vec::new());
        let mut context = BootContext {
            linked: &[],
            archives: &std::collections::BTreeMap::new(),
            build: "test",
            choices: &Choices::default(),
            timing,
            paths: None,
            engine: &mut engine,
            problems: &mut problems,
        };
        boot(&mut context, &available).map(|booted| booted.status)
    };
    assert_eq!(booted(Timing::Deterministic), Err(ModStatus::Skipped(SkipReason::DeterministicSkip)));
    // In play it boots like any content mod: this one has no package, which is what stops it.
    assert_eq!(booted(Timing::Play), Err(ModStatus::Failed("it has no package to read".to_owned())));
    assert!(SkipReason::DeterministicSkip.to_string().contains("deterministic"));
}
