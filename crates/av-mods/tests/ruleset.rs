//! Rulesets (packet 6.6): a package's `[ruleset]` pins the providers of game slots, at most one ruleset runs in a
//! session, the ruleset is recorded in the save's compatibility stamp so a city saved under it refuses to open
//! without it, and the island scenario guest (a standalone crate on the public SDK only) founds its own city, keeps
//! its calendar and goal in guest code and runs with the `economy.demand@1` provider it pins.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{
    BaseSystem, Linked, Manifest, ManifestError, ModId, ModStatus, Mods, Refused, SavedRecord, SavedRuleset, Timing,
    WorldView,
};
use avenue_mod_api::{
    API, CellXZ, Command, Date, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, SystemId, SystemSpec, UiWidget,
    WorldEditCommand, ZoneType,
};
use zip::write::SimpleFileOptions;

use crate::support::{load, paths};

/// The route slot of the game's catalogue, under a test id.
const ROUTES: BaseSystem<'static> = BaseSystem { id: SystemId(100), name: "traffic.routes@1" };

/// The manifest of the native mod `id` at API 1.3 and version 1.0.0, with `capabilities` and `extra` (dependencies,
/// providers, a ruleset) before `[native]`. Leaked, as `Linked` holds a `&'static str`.
fn manifest(id: &str, capabilities: &[&str], extra: &str) -> &'static str {
    let listed = capabilities.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ");
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
         capabilities = [{listed}]\n{extra}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

/// Registers one system replacing the route slot.
#[derive(Default)]
struct Router;

impl Hooks for Router {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
    }
}

/// Registers nothing.
#[derive(Default)]
struct Plain;

impl Hooks for Plain {
    fn register(&self, _r: &mut dyn Registrar) {}
}

fn router_entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Router) } }
}

fn plain_entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Plain) } }
}

/// A route provider `id`: the grant and the `[[providers]]` row of its system.
fn router(id: &str) -> Linked {
    let extra = "[[providers]]\nname = \"router\"\nreplaces = \"traffic.routes@1\"\n";
    Linked { locales: &[], manifest: manifest(id, &["replace-traffic-routes"], extra), entry: router_entry }
}

/// A mod `id` with no system; `extra` goes before `[native]`.
fn plain(id: &str, extra: &str) -> Linked {
    Linked { locales: &[], manifest: manifest(id, &[], extra), entry: plain_entry }
}

/// A ruleset package `id` named `ruleset` at `version`, needing `deps` and pinning `providers` (`slot`, mod).
fn ruleset_package(id: &str, ruleset: &str, version: u32, deps: &[&str], providers: &[(&str, &str)]) -> Linked {
    let mut extra = String::new();
    if !deps.is_empty() {
        extra.push_str("[dependencies]\n");
        for dep in deps {
            extra.push_str(&format!("{dep} = \"*\"\n"));
        }
    }
    let pinned = providers.iter().map(|(slot, owner)| format!("\"{slot}\" = \"{owner}\"")).collect::<Vec<_>>();
    extra.push_str(&format!(
        "[ruleset]\nid = \"{ruleset}\"\nversion = {version}\nproviders = {{ {} }}\n",
        pinned.join(", ")
    ));
    plain(id, &extra)
}

fn id(text: &str) -> ModId {
    ModId::new(text).expect("a valid id")
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

/// Loads the linked mods, all enabled and trusted, and binds them against the route slot.
fn bound(dir: &Path, linked: Vec<Linked>) -> Mods {
    let ids: Vec<String> = linked.iter().map(|l| l.manifest.split('"').nth(1).expect("an id").to_owned()).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut mods = load(dir, linked, &ids, Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    mods
}

// ---------------------------------------------------------------------------------------------
// The manifest.
// ---------------------------------------------------------------------------------------------

/// A wasm manifest at API 1.3 with `extra` after the identity lines.
fn wasm_manifest(extra: &str) -> String {
    format!("id = \"scen\"\nname = \"scen\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n{extra}")
}

/// Behaviour: a `[ruleset]` whose provider is not a required dependency of the package is a manifest error naming
/// `ruleset.providers`; an optional dependency does not count; a required one parses, with its initial state, its
/// goals and the start date as the game keeps it (the Julian day number). Why: the package that pins a provider must
/// load after it and not without it (A6 6.6a).
#[test]
fn ruleset_requires_its_providers_as_dependencies() {
    let table = "[ruleset]\nid = \"island_economy\"\nversion = 1\n\
                 providers = { \"economy.demand@1\" = \"housing-market\" }\n\
                 initial = { name = \"Isle\", funds = 50000, year = 2000, month = 1, day = 1 }\n\
                 goals = [ { id = \"pop10k\", label = \"Reach 10,000 residents\" } ]\n";
    let field_of = |text: &str| match Manifest::parse(text) {
        Err(ManifestError::InvalidRequirement { field, .. }) => field,
        other => panic!("expected a ruleset error, got {other:?}"),
    };
    assert_eq!(field_of(&wasm_manifest(table)), "ruleset.providers", "no dependency at all");
    let optional = format!("[dependencies]\nhousing-market = {{ version = \"*\", optional = true }}\n{table}");
    assert_eq!(field_of(&wasm_manifest(&optional)), "ruleset.providers", "an optional dependency");
    let other = format!("[dependencies]\nflat-demand = \"*\"\n{table}");
    assert_eq!(field_of(&wasm_manifest(&other)), "ruleset.providers", "a dependency on another mod");

    let required = format!("[dependencies]\nhousing-market = \"*\"\n{table}");
    let parsed = Manifest::parse(&wasm_manifest(&required)).expect("a required dependency parses");
    let ruleset = parsed.ruleset.expect("the ruleset is kept");
    assert_eq!((ruleset.id.as_str(), ruleset.version), ("island_economy", 1));
    assert_eq!(ruleset.providers.get("economy.demand@1"), Some(&id("housing-market")));
    let initial = ruleset.initial.expect("the initial state is kept");
    assert_eq!((initial.name.as_str(), initial.funds), ("Isle", 50_000));
    assert_eq!(initial.date(), Date { day_number: 2_451_545, day: 1, month: 0, year: 2000 });
    assert_eq!(ruleset.goals.len(), 1);
    assert_eq!((ruleset.goals[0].id.as_str(), ruleset.goals[0].label.as_str()), ("pop10k", "Reach 10,000 residents"));

    // The table's own rules: API 1.3, a version from 1, a valid slot, a sane start and unique goals.
    let old = wasm_manifest(&required).replace("api = \"1.3\"", "api = \"1.2\"");
    assert!(matches!(Manifest::parse(&old), Err(ManifestError::KeyNeedsApi { ref key, .. }) if key == "ruleset"));
    for (bad, field) in [
        ("version = 1\n", "version = 0\n"),
        ("\"economy.demand@1\"", "\"economy demand\""),
        ("month = 1", "month = 13"),
        ("day = 1", "day = 32"),
        ("funds = 50000", "funds = -1"),
        ("name = \"Isle\"", "name = \" \""),
        ("label = \"Reach 10,000 residents\" }", "label = \"a\" }, { id = \"pop10k\", label = \"b\" }"),
    ] {
        let text = wasm_manifest(&required.replace(bad, field));
        assert!(
            matches!(Manifest::parse(&text), Err(ManifestError::InvalidRequirement { .. })),
            "{field}: {:?}",
            Manifest::parse(&text)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Binding.
// ---------------------------------------------------------------------------------------------

/// Behaviour: a ruleset that pins the route slot to `router-b` while `router-a` took the slot over is refused, naming
/// the slot, the mod it wants and the one bound; the mod that needs the ruleset is refused with it; both routers keep
/// running and `router-a` keeps the slot. Pinning `router-a` instead runs the ruleset, which is then the session's.
/// Why: a ruleset that selects a provider must never run against another implementation of the slot (A6 6.6a).
#[test]
fn ruleset_refuses_when_the_selected_provider_is_not_bound() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let pins_b = ruleset_package("scen", "island", 1, &["router-b"], &[("traffic.routes@1", "router-b")]);
    let mods = bound(
        dir.path(),
        vec![router("router-a"), plain("router-b", ""), pins_b, plain("addon", "[dependencies]\nscen = \"*\"\n")],
    );
    assert_eq!(
        status(&mods, "scen"),
        ModStatus::Refused(Refused::RulesetProviderMissing {
            slot: "traffic.routes@1".to_owned(),
            wanted: id("router-b"),
            bound: Some(id("router-a")),
        })
    );
    let refused = Refused::RulesetProviderMissing {
        slot: "traffic.routes@1".to_owned(),
        wanted: id("router-b"),
        bound: Some(id("router-a")),
    }
    .to_string();
    assert!(refused.contains("router-b") && refused.contains("router-a"), "{refused}");
    assert!(
        matches!(status(&mods, "addon"), ModStatus::Refused(Refused::DependencyRefused { ref dep, .. }) if *dep == id("scen")),
        "{:?}",
        status(&mods, "addon")
    );
    assert!(matches!(status(&mods, "router-a"), ModStatus::Loaded(_)));
    assert!(matches!(status(&mods, "router-b"), ModStatus::Loaded(_)));
    assert_eq!(mods.system_owner("traffic.routes@1"), Some(&id("router-a")));
    assert!(mods.active_ruleset().is_none());

    // The slot nobody took: the ruleset names no bound owner.
    let dir = tempfile::tempdir().expect("a temp folder");
    let pins_b = ruleset_package("scen", "island", 1, &["router-b"], &[("traffic.routes@1", "router-b")]);
    let mods = bound(dir.path(), vec![plain("router-b", ""), pins_b]);
    assert_eq!(
        status(&mods, "scen"),
        ModStatus::Refused(Refused::RulesetProviderMissing {
            slot: "traffic.routes@1".to_owned(),
            wanted: id("router-b"),
            bound: None,
        })
    );

    // The selected provider holds the slot: the ruleset runs.
    let dir = tempfile::tempdir().expect("a temp folder");
    let pins_a = ruleset_package("scen", "island", 1, &["router-a"], &[("traffic.routes@1", "router-a")]);
    let mods = bound(dir.path(), vec![router("router-a"), pins_a, plain("addon", "[dependencies]\nscen = \"*\"\n")]);
    assert!(matches!(status(&mods, "scen"), ModStatus::Loaded(_)), "{:?}", status(&mods, "scen"));
    assert!(matches!(status(&mods, "addon"), ModStatus::Loaded(_)));
    let (owner, ruleset) = mods.active_ruleset().expect("the ruleset runs");
    assert_eq!((owner.as_str(), ruleset.id.as_str(), ruleset.version), ("scen", "island", 1));
}

/// Behaviour: two packages with a ruleset each are both refused, each naming its ruleset and the other package; the
/// session has no ruleset and a mod without one keeps running. Why: at most one ruleset per session, and no order
/// picks a winner (A6 6.6a, the same rule as a contested system).
#[test]
fn two_rulesets_refuse_each_other() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = bound(
        dir.path(),
        vec![
            ruleset_package("scen-a", "alpha", 1, &[], &[]),
            ruleset_package("scen-b", "beta", 2, &[], &[]),
            plain("bystander", ""),
        ],
    );
    assert_eq!(
        status(&mods, "scen-a"),
        ModStatus::Refused(Refused::RulesetConflict { ruleset: "alpha".to_owned(), with: vec![id("scen-b")] })
    );
    assert_eq!(
        status(&mods, "scen-b"),
        ModStatus::Refused(Refused::RulesetConflict { ruleset: "beta".to_owned(), with: vec![id("scen-a")] })
    );
    let text = Refused::RulesetConflict { ruleset: "alpha".to_owned(), with: vec![id("scen-b")] }.to_string();
    assert!(text.contains("alpha") && text.contains("scen-b"), "{text}");
    assert!(mods.active_ruleset().is_none());
    assert!(matches!(status(&mods, "bystander"), ModStatus::Loaded(_)));
}

/// Behaviour: a ruleset package enabled live next to a running ruleset is refused, naming the running package; one
/// whose pinned provider does not own the slot is refused, naming the owner; the running ruleset stays the session's.
/// Why: the boot's rules hold for a live enable too (A6 6.6a).
#[test]
fn a_ruleset_enabled_live_is_checked_like_at_boot() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        router("router-a"),
        plain("router-b", ""),
        ruleset_package("scen-a", "alpha", 1, &[], &[]),
        ruleset_package("scen-b", "beta", 1, &[], &[]),
        ruleset_package("scen-c", "gamma", 1, &["router-b"], &[("traffic.routes@1", "router-b")]),
    ];
    let mut mods = load(dir.path(), linked, &["router-a", "router-b", "scen-a"], Timing::Deterministic);
    mods.bind_systems(&[ROUTES]);
    assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen-a"));

    mods.set_enabled("scen-b", true).expect("saved");
    let error = mods.enable_live("scen-b").expect_err("a second ruleset is refused").to_string();
    assert!(error.contains("beta") && error.contains("scen-a"), "{error}");

    mods.disable_live("scen-a").expect("disabled live");
    mods.set_enabled("scen-c", true).expect("saved");
    let error = mods.enable_live("scen-c").expect_err("the pinned provider does not own the slot").to_string();
    assert!(error.contains("router-b") && error.contains("router-a"), "{error}");
    assert!(mods.active_ruleset().is_none());

    mods.set_enabled("scen-b", true).expect("saved");
    mods.enable_live("scen-b").expect("alone, a ruleset with no pins runs");
    assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen-b"));
}

/// Behaviour: disabling live the provider a running ruleset pins pauses the ruleset (the session has none, the
/// package and the mod needing it are off, the slot is the game's again) and leaves a diagnostic naming the package,
/// the ruleset, the pinned slot and its provider; enabling the provider again brings the ruleset back with it.
/// Why: a ruleset must never run against another implementation of a slot it pins, and the player hears why it
/// stopped (6.6 follow-up: the boot and a live enable were checked, a live disable of the provider was not).
#[test]
fn disabling_the_pinned_provider_live_pauses_the_ruleset_with_a_diagnostic() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let pins_a = ruleset_package("scen", "island", 1, &["router-a"], &[("traffic.routes@1", "router-a")]);
    let mut mods =
        bound(dir.path(), vec![router("router-a"), pins_a, plain("addon", "[dependencies]\nscen = \"*\"\n")]);
    assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen"));

    mods.disable_live("router-a").expect("disabled live");
    assert!(mods.active_ruleset().is_none(), "the ruleset still runs without its provider");
    assert_eq!(mods.system_owner("traffic.routes@1"), None);
    for off in ["scen", "addon"] {
        assert!(!matches!(status(&mods, off), ModStatus::Loaded(_)), "{off}: {:?}", status(&mods, off));
    }
    let missing =
        Refused::RulesetProviderMissing { slot: "traffic.routes@1".to_owned(), wanted: id("router-a"), bound: None };
    let diagnostic = mods.problems().iter().map(ToString::to_string).find(|line| line.starts_with("scen:"));
    let diagnostic = diagnostic.expect("the paused ruleset is told");
    assert!(
        diagnostic.contains("island") && diagnostic.contains("paused") && diagnostic.contains(&missing.to_string()),
        "{diagnostic}"
    );

    mods.enable_live("router-a").expect("enabled live");
    assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen"));
    assert_eq!(mods.system_owner("traffic.routes@1"), Some(&id("router-a")));
    assert!(matches!(status(&mods, "addon"), ModStatus::Loaded(_)), "{:?}", status(&mods, "addon"));
}

// ---------------------------------------------------------------------------------------------
// The save.
// ---------------------------------------------------------------------------------------------

/// Behaviour: a save made while a ruleset runs carries its id, version and package in the compatibility stamp (the
/// package is stamped too); it refuses to open without the package, under another ruleset or under an older version
/// of the same one, with a message naming the ruleset and the package, and opens with it. A city opened without it
/// still saves the ruleset (turning it off does not repair the save). A vanilla session saves nothing and refuses
/// nothing. Why: a scenario's city must not load half broken without its rules (A6 6.6, SCHEMA R8).
#[test]
fn a_save_made_under_a_ruleset_refuses_to_open_without_it() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = bound(dir.path(), vec![ruleset_package("scen", "island", 3, &[], &[])]);
    mods.city_opened(Vec::new());
    let records = mods.city_saving();
    let saved = Mods::saved_ruleset_in(&records).expect("the save names its ruleset");
    assert_eq!(saved, SavedRuleset { id: "island".to_owned(), version: 3, package: "scen".to_owned() });
    assert!(Mods::compat_stamp_in(&records).iter().any(|(id, ..)| id == "scen"), "the package is stamped");
    assert_eq!(mods.ruleset_refusal(&records), None, "it opens under its own ruleset");

    // Without the package.
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut vanilla = bound(dir.path(), Vec::new());
    let why = vanilla.ruleset_refusal(&records).expect("refused without the ruleset");
    assert!(why.contains("'island'") && why.contains("'scen'") && why.contains('3'), "{why}");
    vanilla.city_opened(records.clone());
    let again = vanilla.city_saving();
    assert_eq!(Mods::saved_ruleset_in(&again), Some(saved.clone()), "a re-save keeps the ruleset");

    // Another ruleset, and an older version of the same one.
    for (name, version) in [("other", 3), ("island", 2)] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let other = bound(dir.path(), vec![ruleset_package("scen", name, version, &[], &[])]);
        let why = other.ruleset_refusal(&records).expect("refused under another ruleset");
        assert!(why.contains("'island'"), "{name} {version}: {why}");
    }
    // A newer version of the same ruleset opens it.
    let dir = tempfile::tempdir().expect("a temp folder");
    let newer = bound(dir.path(), vec![ruleset_package("scen", "island", 4, &[], &[])]);
    assert_eq!(newer.ruleset_refusal(&records), None);

    // Vanilla: nothing saved, nothing refused; a modded save without a ruleset names none.
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut empty = bound(dir.path(), Vec::new());
    empty.city_opened(Vec::new());
    assert!(empty.city_saving().is_empty(), "a vanilla city saves no record");
    assert_eq!(empty.ruleset_refusal(&[]), None);
    let stamped = vec![SavedRecord {
        key: av_mods::compat_stamp_key(),
        bytes: av_mods::encode_compat_stamp(&[av_mods::CompatEntry {
            mod_id: "keeper".to_owned(),
            version: "1.0.0".to_owned(),
            reason: String::new(),
        }]),
    }];
    assert_eq!(Mods::saved_ruleset_in(&stamped), None);
    assert_eq!(empty.ruleset_refusal(&stamped), None);
}

// ---------------------------------------------------------------------------------------------
// The island scenario guest, built for wasm32 from its own crate.
// ---------------------------------------------------------------------------------------------

const SCENARIO: &str = "island-scenario";
const PROVIDER: &str = "flat-demand";

fn fixture(name: &str) -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("tests/fixtures").join(name)
}

/// The guests build into the same folder as the economy guests, so the SDK is compiled once for both suites.
fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/economy-guests")
}

/// Builds the guest crate `name` for wasm32 in the debug profile and answers its module.
fn build(name: &str) -> Vec<u8> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(fixture(name).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(guest_target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the guest {name} builds");
    let path = guest_target().join(format!("wasm32-unknown-unknown/debug/{}.wasm", name.replace('-', "_")));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn guest(name: &str) -> &'static [u8] {
    static SCENARIO_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    static PROVIDER_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = if name == SCENARIO { &SCENARIO_WASM } else { &PROVIDER_WASM };
    cell.get_or_init(|| build(name))
}

/// The scenario's own `mod.toml`, as shipped in its package.
fn scenario_manifest() -> String {
    std::fs::read_to_string(fixture(SCENARIO).join("mod.toml")).expect("the scenario has a manifest")
}

/// Writes the package `name` into the mods folder of `dir`: the scenario with its own manifest, the provider with its
/// crate's manifest fragment under identity lines.
fn install(dir: &Path, name: &str) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = if name == SCENARIO {
        scenario_manifest()
    } else {
        let fragment = std::fs::read_to_string(fixture(name).join("mod.toml")).expect("the guest has a manifest");
        format!("id = \"{name}\"\nname = \"{name}\"\nversion = \"1.0.0\"\n{fragment}")
    };
    let file = std::fs::File::create(mods_dir.join(format!("{name}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, guest(name))] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// The packages `names` installed in a fresh `dir` (and only those: a reinstall starts from an empty folder),
/// enabled, loaded deterministic and bound against the game's catalogue: no native code anywhere.
fn boot(dir: &Path, names: &[&str]) -> Mods {
    let _ = std::fs::remove_dir_all(paths(dir).mods_dir);
    for name in names {
        install(dir, name);
    }
    let mut mods = load(dir, Vec::new(), names, Timing::Deterministic);
    mods.bind_base_catalogue();
    mods
}

/// A city of `population` residents.
struct Island {
    population: u32,
}

impl WorldView for Island {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(50_000)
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

/// The commands the mods queued on `CityOpened`.
fn open(mods: &mut Mods, world: &Island) -> Vec<Command> {
    let mut out = Vec::new();
    mods.notify_city_opened(world, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn month(mods: &mut Mods, world: &Island) {
    mods.month(world, &mut MonthEvent { date: Date::default() }, &mut Vec::new());
}

/// The scenario panel's widget `widget`.
fn panel_widget(mods: &Mods, widget: &str) -> UiWidget {
    let panel = mods
        .ui_state()
        .panels()
        .iter()
        .find(|panel| panel.owner.as_str() == SCENARIO)
        .expect("the scenario has a panel");
    panel
        .spec
        .tabs
        .iter()
        .flat_map(|tab| &tab.widgets)
        .find(|candidate| candidate.id() == Some(widget))
        .cloned()
        .unwrap_or_else(|| panic!("the panel has no widget {widget}: {:?}", panel.spec))
}

fn label(mods: &Mods, widget: &str) -> String {
    match panel_widget(mods, widget) {
        UiWidget::Label { text, .. } => text,
        other => panic!("{widget} is not a label: {other:?}"),
    }
}

fn progress(mods: &Mods, widget: &str) -> f32 {
    match panel_widget(mods, widget) {
        UiWidget::Progress { value, .. } => value,
        other => panic!("{widget} is not a progress bar: {other:?}"),
    }
}

/// Behaviour: with the scenario and the provider it pins installed as wasm packages only, the ruleset runs and the
/// provider owns `economy.demand@1`; a new city is founded by the guest with the name, funds and start date of the
/// `[ruleset] initial` table; after three months the goal panel shows the calendar and the population goal; the save
/// names the ruleset, refuses to open without the scenario, and opens with it into the same progress, which the next
/// month carries on, without founding the city again. Why: A6 6.6b, a complete scenario playable without native code.
#[test]
fn island_scenario_founds_runs_and_reopens() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = boot(dir.path(), &[PROVIDER, SCENARIO]);
    assert!(matches!(status(&mods, SCENARIO), ModStatus::Loaded(_)), "{:?}", status(&mods, SCENARIO));
    let ruleset = Manifest::parse(&scenario_manifest()).expect("the manifest parses").ruleset.expect("a ruleset");
    let (owner, active) = mods.active_ruleset().expect("the ruleset runs");
    assert_eq!((owner.as_str(), active), (SCENARIO, &ruleset));
    assert_eq!(mods.system_owner("economy.demand@1"), Some(&id(PROVIDER)), "the pinned provider owns the slot");

    let world = Island { population: 2_500 };
    mods.city_opened(Vec::new());
    let initial = ruleset.initial.clone().expect("the scenario has an initial state");
    let founded =
        WorldEditCommand::FoundCity { name: initial.name.clone(), funds: Money(initial.funds), date: initial.date() };
    let opened = open(&mut mods, &world);
    assert_eq!(
        opened.iter().filter(|c| matches!(c, Command::WorldEdit(WorldEditCommand::FoundCity { .. }))).count(),
        1,
        "{opened:?}"
    );
    assert!(opened.contains(&Command::WorldEdit(founded)), "{opened:?}");
    assert_eq!(label(&mods, "calendar"), "Month 0 of 120");

    for _ in 0..3 {
        month(&mut mods, &world);
    }
    assert_eq!(label(&mods, "calendar"), "Month 3 of 120");
    assert_eq!(progress(&mods, "pop10k"), 0.25);
    let records = mods.city_saving();
    assert_eq!(
        Mods::saved_ruleset_in(&records),
        Some(SavedRuleset { id: ruleset.id.clone(), version: ruleset.version, package: SCENARIO.to_owned() })
    );

    // Reopened without the scenario: refused, by name.
    let without = boot(dir.path(), &[PROVIDER]);
    let why = without.ruleset_refusal(&records).expect("the save refuses to open without its ruleset");
    assert!(why.contains(&format!("'{}'", ruleset.id)) && why.contains(&format!("'{SCENARIO}'")), "{why}");
    drop(without);

    // Reopened with it: the same progress, no second founding, and the next month carries on.
    let mut mods = boot(dir.path(), &[PROVIDER, SCENARIO]);
    assert_eq!(mods.ruleset_refusal(&records), None);
    mods.city_opened(records);
    let opened = open(&mut mods, &world);
    assert!(
        !opened.iter().any(|c| matches!(c, Command::WorldEdit(WorldEditCommand::FoundCity { .. }))),
        "founded again: {opened:?}"
    );
    assert_eq!(label(&mods, "calendar"), "Month 3 of 120");
    month(&mut mods, &Island { population: 10_000 });
    assert_eq!(label(&mods, "calendar"), "Month 4 of 120");
    assert_eq!(progress(&mods, "pop10k"), 1.0);
    assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some(SCENARIO));
}
