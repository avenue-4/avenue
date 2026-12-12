//! The four public official pure-WASM mods (autosave, community fixes, giant city, visual clarity), packed as real
//! `.citymod` archives (`avenue mod pack`), loaded through `Mods::load` from an isolated mods folder: each one runs,
//! sets the rules, decision sites and hooks it owns, and a vanilla run keeps the original rules.
//!
//! The archives come from the folder `AVENUE_OFFICIAL_WASM_DIST` names; nothing is read from a fixed scratch path.
//! Unnamed, the suite skips, but under `AVENUE_NO_SKIP` it fails. Named, the folder must hold every public archive,
//! each a valid package of its own id, or the suite fails (an empty folder fails too). Every archive is trusted at
//! the version its own manifest declares. The network add-on prototype is a separate fixture
//! (`official_wasm_mods_e2e.rs`), not a public package.

use std::path::{Path, PathBuf};

use av_mods::{
    LoadOptions, ModId, ModPaths, ModStatus, Mods, Order, Package, RunState, ShaderSlot, Timing, WorldView, run_inline,
};
use av_sim::traffic_simulator::prior_groups::PriorPolicy;
use avenue_mod_api::query::{ExemplarData, Property};
use avenue_mod_api::rules::OrdinanceTravelFallback;
use avenue_mod_api::{
    CellXZ, Command, Date, DecisionSite, MapColour, Money, MonthEvent, ObjRef, PropertyValue, Query, QueryReply,
    RenderHint, RenderHintKind, Rule, RuleKind, RuleSet, StorageCommand, Tgi, TickEvent, TransportMapPaletteEvent,
    ZoneType,
};

/// The public official mods.
pub(crate) const PUBLIC: [&str; 4] = ["autosave", "community_fixes", "giant_city", "visual_clarity"];
/// The environment variable naming the folder of the packed archives.
pub(crate) const DIST_ENV: &str = "AVENUE_OFFICIAL_WASM_DIST";

/// Each public package's scenario (its test below). `every_public_package_has_its_scenario` holds the ids to
/// [`PUBLIC`], and removing a scenario test breaks the build here.
const SCENARIOS: [(&str, fn()); 4] = [
    ("autosave", autosave_hears_the_month_and_fires_without_errors),
    ("community_fixes", community_fixes_sets_rules_and_answers_decision_sites),
    ("giant_city", giant_city_raises_the_city_limits_and_declares_the_size_stamp),
    ("visual_clarity", visual_clarity_hints_in_play_and_skips_when_deterministic),
];

/// A city with no colour table (every query unsupported).
pub(crate) struct City;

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

/// The transport map's colour table exemplar and its Dirt Road colour property.
pub(crate) const COLOUR_TABLE: Tgi = Tgi { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: 0x0b9e_c13d };
const DIRT_ROAD_COLOUR_PROPERTY: u32 = 0xab9e_c144;
/// The Dirt Road's network type.
pub(crate) const DIRT_ROAD: u8 = 11;

/// A city whose colour table holds the Dirt Road colour `argb`.
struct CityWithColourTable {
    argb: u32,
}

impl WorldView for CityWithColourTable {
    fn date(&self) -> Date {
        City.date()
    }
    fn funds(&self) -> Money {
        City.funds()
    }
    fn residential_population(&self) -> u32 {
        City.residential_population()
    }
    fn city_cells(&self) -> (u32, u32) {
        City.city_cells()
    }
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        City.zone_at(cell)
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        City.saved_id(object)
    }
    fn query(&self, q: &Query) -> QueryReply {
        match q {
            Query::Exemplar(tgi) if *tgi == COLOUR_TABLE => QueryReply::Exemplar(Some(ExemplarData {
                tgi: COLOUR_TABLE,
                properties: vec![Property {
                    id: DIRT_ROAD_COLOUR_PROPERTY,
                    value: PropertyValue::U32(vec![self.argb]),
                }],
            })),
            _ => QueryReply::Unsupported,
        }
    }
}

/// The map's own colours: Road and Highway drawn in their colours, the rest grey.
pub(crate) const ROAD_COLOUR: u32 = 0xff30_305f;
pub(crate) const HIGHWAY_COLOUR: u32 = 0xff50_7d50;

/// A palette event of the transport map drawing the extra networks `extra`.
pub(crate) fn palette_event(extra: u32) -> TransportMapPaletteEvent {
    let mut base = [0xff80_8080; 14];
    base[3] = ROAD_COLOUR;
    base[8] = HIGHWAY_COLOUR;
    TransportMapPaletteEvent { revision: 1, base, extra_networks: extra }
}

/// The folder of the packed archives, checked: `None` (the test skips) only when no folder is named and skips are
/// allowed. A named folder must hold every archive of `ids`, each a valid package of its own id; anything missing
/// or wrong fails the test, listed whole.
pub(crate) fn dist_holding(ids: &[&str]) -> Option<PathBuf> {
    let Some(dir) = std::env::var_os(DIST_ENV).map(PathBuf::from) else {
        assert!(!av_test::skips_fail(), "{DIST_ENV} names no folder of the official archives (AVENUE_NO_SKIP)");
        eprintln!("skipped: {DIST_ENV} names no folder of the official archives");
        return None;
    };
    assert!(dir.is_dir(), "{DIST_ENV}: the folder {} is missing", dir.display());
    let problems: Vec<String> = ids
        .iter()
        .filter_map(|id| {
            let archive = dir.join(format!("{id}.citymod"));
            match Package::open(&archive) {
                Ok(package) if package.manifest().id.as_str() == *id => None,
                Ok(package) => Some(format!("{} holds the mod {}", archive.display(), package.manifest().id)),
                Err(error) => Some(format!("{}: {error}", archive.display())),
            }
        })
        .collect();
    assert!(problems.is_empty(), "{DIST_ENV} = {}: {problems:#?}", dir.display());
    Some(dir)
}

/// The folder of the public archives.
fn dist() -> Option<PathBuf> {
    dist_holding(&PUBLIC)
}

/// Loads `ids` from `dist` into a fresh isolated mods folder, enabled and trusted at the version each archive
/// declares, never the owner's settings; `settings` writes `ModSettings/<id>.toml` files first.
pub(crate) fn boot_with(
    dist: &Path,
    ids: &[&str],
    timing: Timing,
    enabled: bool,
    settings: &[(&str, &str)],
) -> (Mods, PathBuf) {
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
        let package = Package::open(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()));
        std::fs::copy(&archive, paths.mods_dir.join(format!("{id}.citymod"))).expect("copy the archive");
        choices.set_enabled(ModId::new(*id).expect("id"), enabled);
        choices.set_trusted(package.manifest().trust_key(), true);
    }
    for (id, text) in settings {
        std::fs::write(paths.settings_dir.join(format!("{id}.toml")), text).expect("mod settings");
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
pub(crate) fn load(dist: &Path, ids: &[&str], timing: Timing) -> (Mods, PathBuf) {
    let (mut mods, root) = boot_with(dist, ids, timing, true, &[]);
    mods.notify_city_opened(&City, &mut Vec::new());
    mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, 5.0, &mut Vec::new());
    (mods, root)
}

/// The mods switched on live in a running game, in order, so each one hears `Enabled`; then a city opens.
pub(crate) fn load_live_with(dist: &Path, ids: &[&str], settings: &[(&str, &str)]) -> (Mods, PathBuf) {
    let (mut mods, root) = boot_with(dist, ids, Timing::Play, false, settings);
    for id in ids {
        mods.enable_live_in(&City, id, &mut Vec::new()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    mods.notify_city_opened(&City, &mut Vec::new());
    mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, 5.0, &mut Vec::new());
    (mods, root)
}

pub(crate) fn load_live(dist: &Path, ids: &[&str]) -> (Mods, PathBuf) {
    load_live_with(dist, ids, &[])
}

pub(crate) fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows()
        .into_iter()
        .find(|row| row.id.as_str() == id)
        .map(|row| row.status)
        .unwrap_or_else(|| panic!("no row for {id}"))
}

pub(crate) fn assert_running(mods: &Mods, id: &str) {
    assert_eq!(status(mods, id), ModStatus::Loaded(RunState::Running), "{id}");
    let stats = mods.stats(id).expect("stats");
    assert_eq!((stats.cuts, stats.overruns), (0, 0), "{id}: {stats:?}");
}

/// Behaviour: every public package has exactly one scenario here, and with the archives present all four load
/// together cleanly and run.
/// Why: the public suite is a release gate; a package without its scenario would pass by being left out.
#[test]
fn every_public_package_has_its_scenario() {
    let mut covered: Vec<&str> = SCENARIOS.iter().map(|(id, _)| *id).collect();
    covered.sort_unstable();
    assert_eq!(covered, PUBLIC, "one scenario per public package");
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &PUBLIC);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    for id in PUBLIC {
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
    // B0409: the original's 0x16 plus the four rail travel types (3, 5, 7, 8), and their group table.
    assert_eq!(
        rules.get(RuleKind::PathPriorCheckTravelTypes),
        Some(&Rule::PathPriorCheckTravelTypes(0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8))
    );
    assert!(matches!(rules.get(RuleKind::PathPriorGroups), Some(Rule::PathPriorGroups(rows)) if rows.len() == 4));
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
    // Installing the fixes adds no network to the transport map: inclusion is a requester's rule.
    assert_eq!(rules.get(RuleKind::TransportMapExtraNetworks), None);
    // The mod subscribes to every decision site and to nothing else.
    let expected = DecisionSite::ALL.iter().fold(0u64, |mask, site| mask | 1 << *site as u32);
    assert_eq!(mods.decision_mask(), expected, "the decision sites the mod answers");
    let _ = std::fs::remove_dir_all(root);
}

/// The group table of `rules` as the engine's simulation reads it.
fn engine_rows(rules: &RuleSet) -> Vec<framework::extension::rules::PriorGroupRow> {
    let Some(Rule::PathPriorGroups(rows)) = rules.get(RuleKind::PathPriorGroups) else {
        panic!("no group table: {:?}", rules.get(RuleKind::PathPriorGroups))
    };
    rows.iter()
        .map(|row| framework::extension::rules::PriorGroupRow {
            travel_type: row.travel_type,
            group: row.group,
            rebuild_source: row.rebuild_source,
        })
        .collect()
}

/// Behaviour: the group table the packaged fixes publish resolves, in the engine's own policy, to exactly the policy
/// the old mask alone resolved to (the documented legacy mapping); turning B0409 off leaves neither rule.
/// Why: the grouping moved from the engine into the package as data; the move must not change a single checked
/// type, group or rebuild source.
#[test]
fn community_fixes_publishes_the_old_grouping_as_data() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &["community_fixes"]);
    let rules = mods.merged_rules();
    let Some(Rule::PathPriorCheckTravelTypes(mask)) = rules.get(RuleKind::PathPriorCheckTravelTypes) else {
        panic!("no checked mask")
    };
    let table = PriorPolicy::from_table(*mask, &engine_rows(rules)).expect("the engine accepts the table");
    assert_eq!(table, PriorPolicy::from_legacy_mask(*mask));
    assert_ne!(table, PriorPolicy::ORIGINAL);
    let _ = std::fs::remove_dir_all(root);

    let (off, root) =
        load_live_with(&dist, &["community_fixes"], &[("community_fixes", "b0409_rail_level_jumping = false\n")]);
    assert_running(&off, "community_fixes");
    let rules = off.merged_rules();
    assert_eq!(rules.get(RuleKind::PathPriorCheckTravelTypes), None);
    assert_eq!(rules.get(RuleKind::PathPriorGroups), None);
    let _ = std::fs::remove_dir_all(root);
}

/// Behaviour: the packaged fixes style the Dirt Road only when the map draws it: in the colour table's own colour
/// when the city has one, else the Highway's; with no extra network they answer nothing.
/// Why: the colour moved from the engine into the package; the colour must follow the data the package reads, and
/// installing the fixes must never add a road to the map.
#[test]
fn community_fixes_styles_only_a_drawn_dirt_road() {
    let Some(dist) = dist() else { return };
    let (mut mods, root) = load_live(&dist, &["community_fixes"]);
    let cf = ModId::new("community_fixes").expect("id");
    let mut out: Vec<Order> = Vec::new();
    assert_eq!(mods.transport_map_palette(&City, &palette_event(0), &mut out), []);
    assert_eq!(mods.transport_map_palette(&City, &palette_event(1 << 7), &mut out), []);
    let fallback = mods.transport_map_palette(&City, &palette_event(1 << DIRT_ROAD), &mut out);
    assert_eq!(fallback, [(cf.clone(), vec![MapColour { network_type: DIRT_ROAD, argb: HIGHWAY_COLOUR }])]);
    let own = CityWithColourTable { argb: 0xff12_3456 };
    let styled = mods.transport_map_palette(&own, &palette_event(1 << DIRT_ROAD), &mut out);
    assert_eq!(styled, [(cf, vec![MapColour { network_type: DIRT_ROAD, argb: 0xff12_3456 }])]);
    assert!(out.is_empty(), "the palette is view-only: {out:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// How a visual_clarity package sharpens the image, as its own manifest documents it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sharpening {
    /// No `[[shader]]`: the strength is the `CasStrength` render hint the renderer's own pass reads (the API 1.1
    /// package).
    Hint,
    /// A `[[shader]]` in the post slot: the package's own CAS pass, whose strength (`params[0].x`, 0 to 1) the mod
    /// sets with `SetShaderParam`; no `CasStrength` hint (the API 1.3 package).
    PostShader,
}

/// The sharpening the visual_clarity archive of `dist` declares.
fn vc_sharpening(dist: &Path) -> Sharpening {
    let archive = dist.join("visual_clarity.citymod");
    let package = Package::open(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()));
    let shaders = &package.manifest().shaders;
    match shaders.as_slice() {
        [] => Sharpening::Hint,
        [shader] if shader.slot == ShaderSlot::Post => Sharpening::PostShader,
        other => panic!("{}: visual_clarity declares the shaders {other:?}", archive.display()),
    }
}

/// visual_clarity's defaults are in force in `mods`, the way its package `sharpening` documents them: 35 %
/// sharpening and 8x anisotropic filtering, and nothing else.
fn assert_vc_defaults(mods: &Mods, sharpening: Sharpening) {
    let hints = mods.render_hints();
    assert_eq!(hints.get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(8)));
    let (params, _) = mods.shader_params();
    let shaders = mods.active_shaders().shaders();
    match sharpening {
        Sharpening::Hint => {
            assert_eq!(hints.get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(35)));
            assert_eq!(hints.iter().count(), 2, "visual_clarity emits exactly its two hints");
            assert!(shaders.is_empty(), "a hint-only package installs no shader: {shaders:?}");
            assert!(params.iter().all(|p| *p == [0.0; 4]), "a hint-only package sets no parameter: {params:?}");
        }
        Sharpening::PostShader => {
            assert_eq!(hints.get(RenderHintKind::CasStrength), None, "the sharpening is the package's own pass");
            assert_eq!(hints.iter().count(), 1, "visual_clarity emits only the anisotropy hint");
            let ours: Vec<_> = shaders.iter().filter(|s| s.mod_id.as_str() == "visual_clarity").collect();
            assert!(
                matches!(ours.as_slice(), [one] if one.slot == ShaderSlot::Post && !one.source.trim().is_empty()),
                "visual_clarity installs exactly one post shader: {ours:?}"
            );
            assert_eq!(params[0], [0.35, 0.0, 0.0, 0.0], "the CAS strength 35 % as params[0].x");
            assert!(params[1..].iter().all(|p| *p == [0.0; 4]), "only params[0] is set: {params:?}");
        }
    }
}

/// Behaviour: in play visual_clarity hands the renderer its default sharpening and filtering, the way its package
/// version documents them (the API 1.1 package: the `CasStrength` and `Anisotropy` hints; the API 1.3 package: its own
/// CAS post shader at 0.35 through `SetShaderParam`, and the `Anisotropy` hint); in a deterministic run it is skipped
/// and leaves no hint, shader or parameter.
/// Why: pixels only; the release gate must hold whichever documented package the folder carries.
#[test]
fn visual_clarity_hints_in_play_and_skips_when_deterministic() {
    let Some(dist) = dist() else { return };
    let sharpening = vc_sharpening(&dist);
    let (mods, root) = load_live(&dist, &["visual_clarity"]);
    assert_running(&mods, "visual_clarity");
    assert_vc_defaults(&mods, sharpening);
    let (det, root2) = load(&dist, &["visual_clarity"], Timing::Deterministic);
    assert!(matches!(status(&det, "visual_clarity"), ModStatus::Skipped(_)), "{:?}", status(&det, "visual_clarity"));
    assert_eq!(det.render_hints().iter().count(), 0);
    assert!(det.active_shaders().is_empty(), "{:?}", det.active_shaders());
    assert!(det.shader_params().0.iter().all(|p| *p == [0.0; 4]), "{:?}", det.shader_params());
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
    let (mut mods, root) = boot_with(&dist, &PUBLIC, Timing::Play, true, &[]);
    let mut out = Vec::new();
    mods.notify_enabled(&City, &mut out);
    let rules = mods.merged_rules();
    assert_eq!(rules.get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
    assert_eq!(rules.get(RuleKind::MaxRegionUnits), Some(&Rule::MaxRegionUnits(16)));
    assert_eq!(
        rules.get(RuleKind::PluginScan),
        Some(&Rule::PluginScan(avenue_mod_api::rules::PluginScan::ExtensionAndMagic))
    );
    assert_vc_defaults(&mods, vc_sharpening(&dist));
    let _ = std::fs::remove_dir_all(root);
}
