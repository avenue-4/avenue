//! The five official pure-WASM mods, packed as real `.citymod` archives (`avenue mod pack`), loaded through
//! `Mods::load` from an isolated mods folder: each one runs, sets the rules and decision sites it owns, and a
//! vanilla run keeps the original rules. The archives come from `AVENUE_OFFICIAL_WASM_DIST` (default
//! `/tmp/orch/phase2/official_dist`); a missing default folder skips the test, but never under `AVENUE_NO_SKIP` or when `AVENUE_OFFICIAL_WASM_DIST` names
//! a missing folder (that fails); a present folder must hold all five.

use std::path::{Path, PathBuf};

use av_mods::{LoadOptions, ModId, ModPaths, ModStatus, Mods, Order, RunState, Timing, WorldView, run_inline};
use avenue_mod_api::rules::OrdinanceTravelFallback;
use avenue_mod_api::{
    CellXZ, Command, Date, DecisionSite, Money, MonthEvent, ObjRef, RenderHint, RenderHintKind, Rule, RuleKind,
    RuleSet, StorageCommand, TickEvent, ZoneType,
};

const IDS: [&str; 5] = ["autosave", "visual_clarity", "community_fixes", "nam", "giant_city"];
const DEFAULT_DIST: &str = "/tmp/orch/phase2/official_dist";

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

/// The folder of the packed archives. `None` (the test skips) only when the default folder is absent and skips are
/// allowed; an explicitly named folder that is missing, or `AVENUE_NO_SKIP`, fails the test instead.
fn dist() -> Option<PathBuf> {
    let named = std::env::var_os("AVENUE_OFFICIAL_WASM_DIST");
    let dir = named.clone().map_or_else(|| PathBuf::from(DEFAULT_DIST), PathBuf::from);
    if dir.is_dir() {
        return Some(dir);
    }
    assert!(
        named.is_none() && !av_test::skips_fail(),
        "the official dist folder {} is missing (AVENUE_OFFICIAL_WASM_DIST / AVENUE_NO_SKIP forbid skipping)",
        dir.display()
    );
    eprintln!("skipped: no official dist folder at {}", dir.display());
    None
}

/// Loads `ids` from `dist` into a fresh isolated mods folder, enabled and trusted, never the owner's settings.
fn boot(dist: &Path, ids: &[&str], timing: Timing, enabled: bool) -> (Mods, PathBuf) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "av-e2e-official-wasm-{}-{seq}-{:?}-{}",
        std::process::id(),
        timing,
        ids.join("+")
    ));
    let _ = std::fs::remove_dir_all(&root);
    let paths = ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    let mut choices = av_mods::Choices::default();
    for id in ids {
        let archive = dist.join(format!("{id}.citymod"));
        assert!(archive.is_file(), "{} is missing", archive.display());
        std::fs::copy(&archive, paths.mods_dir.join(format!("{id}.citymod"))).expect("copy the archive");
        choices.set_enabled(ModId::new(*id).expect("id"), enabled);
        for version in ["0.1.0", "0.2.0"] {
            choices.set_trusted(format!("{id}@{version}"), true);
        }
    }
    if ids.contains(&"nam") {
        // The experimental dirt-road access patch is off by default; the test turns it on to see its rule.
        std::fs::write(paths.settings_dir.join("nam.toml"), "enable_dirt_road_access_patch = true\n")
            .expect("nam settings");
    }
    av_mods::ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing,
        spawn: run_inline(),
    });
    (mods, root)
}

/// The mods as the game boots them (enabled at the start): `Enabled` is not sent, `CityOpened` is.
fn load(dist: &Path, ids: &[&str], timing: Timing) -> (Mods, PathBuf) {
    let (mut mods, root) = boot(dist, ids, timing, true);
    mods.notify_city_opened(&City, &mut Vec::new());
    mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, 5.0, &mut Vec::new());
    (mods, root)
}

/// The mods switched on live in a running game, in order, so each one hears `Enabled`; then a city opens.
fn load_live(dist: &Path, ids: &[&str]) -> (Mods, PathBuf) {
    let (mut mods, root) = boot(dist, ids, Timing::Play, false);
    for id in ids {
        mods.enable_live_in(&City, id, &mut Vec::new()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    mods.notify_city_opened(&City, &mut Vec::new());
    mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, 5.0, &mut Vec::new());
    (mods, root)
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows()
        .into_iter()
        .find(|row| row.id.as_str() == id)
        .map(|row| row.status)
        .unwrap_or_else(|| panic!("no row for {id}"))
}

fn assert_running(mods: &Mods, id: &str) {
    assert_eq!(status(mods, id), ModStatus::Loaded(RunState::Running), "{id}");
    let stats = mods.stats(id).expect("stats");
    assert_eq!((stats.cuts, stats.overruns), (0, 0), "{id}: {stats:?}");
}

#[test]
fn all_five_official_citymods_load_cleanly() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &IDS);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    for id in IDS {
        assert_running(&mods, id);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn community_fixes_sets_rules_and_answers_decision_sites() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &["community_fixes"]);
    assert_running(&mods, "community_fixes");
    let rules = mods.merged_rules();
    assert_ne!(*rules, RuleSet::default(), "the fixes change the original rules");
    // B0401: per start edge (west, north, east, south), the edges a neighbour commute may end on.
    assert_eq!(
        rules.get(RuleKind::NeighborCommuteEdges),
        Some(&Rule::NeighborCommuteEdges([0b0101, 0b1010, 0b0101, 0b1010]))
    );
    // B0409: the original's 0x16 plus the four rail travel types (3, 5, 7, 8).
    assert_eq!(
        rules.get(RuleKind::PathPriorCheckTravelTypes),
        Some(&Rule::PathPriorCheckTravelTypes(0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8))
    );
    // B0422: the Carpool Incentive no longer cuts car volume.
    assert_eq!(
        rules.get(RuleKind::OrdinanceCarVolumeCut),
        Some(&Rule::OrdinanceCarVolumeCut { ordinance: 0xa2bf_1ddc, applies: false })
    );
    assert_eq!(
        rules.get(RuleKind::OrdinanceTravelStrategyFallback),
        Some(&Rule::OrdinanceTravelStrategyFallback(vec![OrdinanceTravelFallback {
            ordinance: 0xa2bf_1ddc,
            strategy: [5, -5, 0, 5, 0, -5, 5, -5, 0],
        }]))
    );
    // B0428: the mirrored path types of left-hand drive.
    assert_eq!(rules.get(RuleKind::LeftHandMirroredPathTypes), Some(&Rule::LeftHandMirroredPathTypes(0xFA)));
    // The mod subscribes to every decision site and to nothing else.
    let expected = DecisionSite::ALL.iter().fold(0u64, |mask, site| mask | 1 << *site as u32);
    assert_eq!(mods.decision_mask(), expected, "the decision sites the mod answers");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn visual_clarity_hints_in_play_and_skips_when_deterministic() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &["visual_clarity"]);
    assert_running(&mods, "visual_clarity");
    // The defaults: 35 % sharpening and 8x anisotropic filtering, and no other hint.
    let hints = mods.render_hints();
    assert_eq!(hints.get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(35)));
    assert_eq!(hints.get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(8)));
    assert_eq!(hints.iter().count(), 2, "visual_clarity emits exactly its two hints");
    let (det, root2) = load(&dist, &["visual_clarity"], Timing::Deterministic);
    assert!(matches!(status(&det, "visual_clarity"), ModStatus::Skipped(_)), "{:?}", status(&det, "visual_clarity"));
    assert_eq!(det.render_hints().iter().count(), 0);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(root2);
}

#[test]
fn nam_sets_its_network_rules_and_skips_when_deterministic() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &["community_fixes", "nam"]);
    assert_running(&mods, "nam");
    let rules = mods.merged_rules();
    assert_eq!(rules.get(RuleKind::ExemplarPatching), Some(&Rule::ExemplarPatching(true)));
    // Road | Street | Avenue | One-Way Road | Dirt Road.
    assert_eq!(
        rules.get(RuleKind::LotRoadAccessNetworks),
        Some(&Rule::LotRoadAccessNetworks(1 << 0 | 1 << 3 | 1 << 6 | 1 << 10 | 1 << 11))
    );
    // The game's seven tunnel networks, then Dirt Road, Street and Light Rail.
    assert_eq!(
        rules.get(RuleKind::TunnelRoutedNetworkTypes),
        Some(&Rule::TunnelRoutedNetworkTypes(vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8]))
    );
    let (det, root2) = load(&dist, &["nam"], Timing::Deterministic);
    assert!(matches!(status(&det, "nam"), ModStatus::Skipped(_)));
    assert!(det.merged_rules().is_empty());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(root2);
}

#[test]
fn giant_city_raises_the_city_limits_and_declares_the_size_stamp() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &["giant_city"]);
    assert_running(&mods, "giant_city");
    let rules = mods.merged_rules();
    assert_eq!(rules.get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
    assert_eq!(rules.get(RuleKind::MaxRegionUnits), Some(&Rule::MaxRegionUnits(16)));
    let row = mods.rows().into_iter().find(|row| row.id.as_str() == "giant_city").expect("row");
    assert!(row.breaks_original_saves, "breaks_original_saves = \"beyond-original-size\"");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn autosave_hears_the_month_and_fires_without_errors() {
    let Some(dist) = dist() else { return };
    let (mut mods, root) = load_live(&dist, &["autosave"]);
    assert_running(&mods, "autosave");
    let before = mods.stats("autosave").expect("stats").calls;
    // The mod saves every 6th month counted from the city opening: five months ask for nothing, the sixth asks once.
    let mut month = |n: u32| {
        let mut out: Vec<Order> = Vec::new();
        mods.month(
            &City,
            &mut MonthEvent {
                date: Date { day_number: 30 * n, day: 1, month: u8::try_from(n % 12 + 1).expect("month"), year: 2000 },
            },
            &mut out,
        );
        out.into_iter().map(|order| order.command).collect::<Vec<Command>>()
    };
    for n in 1..=5 {
        let asked = month(n);
        assert!(!asked.contains(&Command::Storage(StorageCommand::RequestAutoSave)), "month {n}: {asked:?}");
    }
    let asked = month(6);
    assert_eq!(
        asked.iter().filter(|c| **c == Command::Storage(StorageCommand::RequestAutoSave)).count(),
        1,
        "the sixth month asks for exactly one auto-save: {asked:?}"
    );
    let stats = mods.stats("autosave").expect("stats");
    assert!(stats.calls >= before + 6, "autosave was called by the Month hook");
    assert_eq!((stats.cuts, stats.overruns), (0, 0));
    assert_running(&mods, "autosave");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_vanilla_run_keeps_the_original_rules() {
    let mods = Mods::none();
    assert!(mods.merged_rules().is_empty());
    assert_eq!(*mods.merged_rules(), RuleSet::default());
    assert_eq!(mods.decision_mask(), 0);
    let Some(dist) = dist() else { return };
    let (empty, root) = load(&dist, &[], Timing::Play);
    assert!(empty.merged_rules().is_empty());
    assert_eq!(empty.decision_mask(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn boot_enabled_publishes_startup_rules_before_any_city_opens() {
    let Some(dist) = dist() else { return };
    let (mut mods, root) = boot(&dist, &IDS, Timing::Play, true);
    let mut out = Vec::new();
    mods.notify_enabled(&City, &mut out);
    let rules = mods.merged_rules();
    assert_eq!(rules.get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
    assert_eq!(rules.get(RuleKind::MaxRegionUnits), Some(&Rule::MaxRegionUnits(16)));
    assert_eq!(
        rules.get(RuleKind::PluginScan),
        Some(&Rule::PluginScan(avenue_mod_api::rules::PluginScan::ExtensionAndMagic))
    );
    assert_eq!(rules.get(RuleKind::ExemplarPatching), Some(&Rule::ExemplarPatching(true)));
    let hints = mods.render_hints();
    assert_eq!(hints.get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(35)));
    assert_eq!(hints.get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(8)));
    let _ = std::fs::remove_dir_all(root);
}
