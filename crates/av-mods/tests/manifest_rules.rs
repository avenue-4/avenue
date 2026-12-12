//! What the load does with what a manifest says and a mod declares: save-record key collisions, subscriptions to
//! hooks the game does not call yet, `[settings.*]` merged with `register()`, `capabilities`, and render hints
//! (port-only rules of the mod host; the original has no mod API).

use std::cell::RefCell;
use std::path::Path;

use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModPaths, ModStatus, ModWarning, Mods, Refused,
    RunState, Timing, WorldView, record_key, run_inline,
};
use avenue_mod_api::{
    API, CellXZ, Command, Date, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, RenderHint,
    RenderHintKind, SettingKind, SettingSpec, SimHost, ZoneType,
};
use avenue_mod_api::{CameraCommand, EconomyCommand};

/// A world that remembers the render hints it was handed.
#[derive(Default)]
struct World {
    hints: RefCell<Vec<RenderHint>>,
}

impl WorldView for World {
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
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
    fn apply_command(&self, _owner: &str, command: &Command) -> Result<(), String> {
        if let Command::Camera(CameraCommand::SetRenderHint(hint)) = command {
            self.hints.borrow_mut().push(*hint);
        }
        Ok(())
    }
}

fn manifest(id: &str, extra: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

/// Loads the linked mods, all enabled and trusted.
fn load(dir: &Path, linked: Vec<Linked>) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for entry in &linked {
        let parsed = av_mods::Manifest::parse(entry.manifest).expect("a valid manifest");
        choices.set_enabled(parsed.id.clone(), true);
        choices.set_trusted(parsed.trust_key(), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn status_of(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

struct Monthly;
impl Hooks for Monthly {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

fn monthly() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Monthly) } }
}

/// `record_key("aq") == record_key("c1")`: 'a' ^ 'c' = 2 lands, rotated by 5, on bit 6, which 'q' ^ '1' = 0x40
/// cancels. A save keeps one record per key, so the second mod could only overwrite the first one's.
#[test]
fn a_mod_whose_record_key_is_taken_is_refused() {
    assert_eq!(record_key("aq"), record_key("c1"));
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("aq", ""), entry: monthly },
        Linked { locales: &[], manifest: manifest("c1", ""), entry: monthly },
    ];
    let mods = load(dir.path(), linked);
    assert_eq!(status_of(&mods, "aq"), ModStatus::Loaded(RunState::Running));
    let with = ModId::new("aq").expect("a valid id");
    assert_eq!(status_of(&mods, "c1"), ModStatus::Refused(Refused::RecordKeyCollision { key: record_key("aq"), with }));
    assert!(mods.problems().iter().any(|p| matches!(p, ModError::Declaration { id, .. } if id.as_str() == "c1")));
    let keys: Vec<u32> = mods.city_saving().iter().map(|record| record.key).collect();
    assert_eq!(keys, [record_key("aq")], "one record per key");
}

#[test]
fn a_mod_alone_with_its_key_loads() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("c1", ""), entry: monthly }]);
    assert_eq!(status_of(&mods, "c1"), ModStatus::Loaded(RunState::Running));
}

struct Early;
impl Hooks for Early {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::PlaceLot);
    }
}

/// The subscription stays (the hook is wired later without breaking the mod) and the load says it will not run.
#[test]
fn a_subscription_to_an_unwired_hook_is_kept_and_warned_about() {
    assert!(av_mods::is_wired(Hook::Month) && !av_mods::is_wired(Hook::PlaceLot));
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Early) } };
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("early", ""), entry }]);
    assert_eq!(status_of(&mods, "early"), ModStatus::Loaded(RunState::Running));
    assert!(mods.wants(Hook::PlaceLot));
    let id = ModId::new("early").expect("a valid id");
    assert_eq!(mods.warnings(), [ModWarning::UnwiredHook { id, hook: Hook::PlaceLot }]);
    assert!(mods.warnings()[0].to_string().contains("place_lot"));
    assert!(mods.problems().is_empty(), "a warning is not a problem: {:?}", mods.problems());
}

struct Configured;
impl Hooks for Configured {
    fn register(&self, r: &mut dyn Registrar) {
        r.setting(SettingSpec { key: "extra", label: "Extra", kind: SettingKind::Bool { default: true } });
        r.setting(SettingSpec {
            key: "every",
            label: "Every N months",
            kind: SettingKind::Int { default: 1, min: 1, max: 12 },
        });
        r.setting(SettingSpec { key: "clash", label: "Clash", kind: SettingKind::Bool { default: true } });
    }
}

const SETTINGS: &str = r#"
[settings.every]
kind = "int"
default = 1
min = 1
max = 12
label = "Every N months"

[settings.only_toml]
kind = "string"
default = "x"
label = "Only in the manifest"

[settings.clash]
kind = "int"
default = 3
label = "Clash"
"#;

/// The manifest's settings come first in its order; `register` adds its own keys after; a key both declare
/// differently keeps the manifest's.
#[test]
fn manifest_settings_merge_with_registered_ones() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Configured) } };
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("configured", SETTINGS), entry }]);
    let page = mods.settings_page("configured").expect("the mod has a page");
    let keys: Vec<&str> = page.controls.iter().map(|control| control.key.as_str()).collect();
    assert_eq!(keys, ["every", "only_toml", "clash", "extra"]);
    let clash = &page.controls[2];
    assert_eq!(clash.default, avenue_mod_api::SettingValue::Int(3), "the manifest's declaration is used");
}

/// Behaviour: a key `register()` declares differently from `mod.toml` is a warning naming the key, not a problem;
/// the mod runs with the manifest's declaration.
/// Why: the manifest is the one source of a mod's settings; a stale `r.setting()` left in older code must not stop
/// the mod, but its author should hear about the disagreement.
#[test]
fn different_redeclaration_warns() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Configured) } };
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("configured", SETTINGS), entry }]);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    let warned: Vec<_> = mods
        .warnings()
        .iter()
        .filter_map(|warning| match warning {
            ModWarning::SettingRedeclared { id, key, .. } => Some((id.as_str(), key.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(warned, [("configured", "clash")]);
    assert!(mods.warnings()[0].to_string().contains("mod.toml"), "{}", mods.warnings()[0]);
}

/// Declares again, from code, exactly what the manifest declares.
struct Repeats;
impl Hooks for Repeats {
    fn register(&self, r: &mut dyn Registrar) {
        r.setting(SettingSpec {
            key: "every",
            label: "Every N months",
            kind: SettingKind::Int { default: 1, min: 1, max: 12 },
        });
    }
}

/// Behaviour: a key `register()` declares exactly as `mod.toml` does is neither a warning nor a problem.
/// Why: mods written before the manifest held the settings declare them in both places; that stays valid.
#[test]
fn identical_redeclaration_is_silent() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Repeats) } };
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("repeats", SETTINGS), entry }]);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert!(mods.warnings().is_empty(), "{:?}", mods.warnings());
    assert_eq!(mods.settings_page("repeats").expect("a page").controls.len(), 3);
}

/// What `ReadsOnlyToml` read in its last `Month`.
static READ: std::sync::Mutex<Option<avenue_mod_api::SettingValue>> = std::sync::Mutex::new(None);

/// Reads a setting it never declares from code.
struct ReadsOnlyToml;
impl Hooks for ReadsOnlyToml {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        *READ.lock().expect("not poisoned") = host.setting("only_toml");
    }
}

/// Behaviour: a setting declared only in `mod.toml` is served to the mod, at its default, with no `r.setting()`.
/// Why: the manifest is the one source of a mod's settings; code need not repeat it.
#[test]
fn setting_declared_only_in_manifest_is_served() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(ReadsOnlyToml) } };
    let mut mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("reader", SETTINGS), entry }]);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    mods.month(&World::default(), &mut MonthEvent { date: Date::default() }, &mut Vec::new());
    assert_eq!(*READ.lock().expect("not poisoned"), Some(avenue_mod_api::SettingValue::Text("x".to_owned())));
}

/// Deposits, sets an absurd texture pool and a NaN fade distance, and listens to a traffic hook.
struct Greedy;
impl Hooks for Greedy {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::VehicleSpawn);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Economy(EconomyCommand::Deposit(Money(5))));
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::TexturePoolMb(1 << 20))));
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::VehicleFadeDistance(f32::NAN))));
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::ZoomLodBias(-1))));
    }
}

fn greedy() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Greedy) } }
}

/// The commands of one month, in order; the world is handed each of them, as the game does.
fn month(mods: &mut Mods, world: &World) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(world, &mut MonthEvent { date: Date::default() }, &mut out);
    for order in &out {
        world.apply_command(&order.owner, &order.command).expect("the world takes it");
    }
    out.into_iter().map(|order| order.command).collect()
}

/// Listed capabilities are enforced: no `funds`, no deposit; no `traffic`, no traffic hook; `render-hints`
/// listed, so the hints go through, clamped, and a NaN is dropped.
#[test]
fn listed_capabilities_are_enforced_and_render_hints_are_clamped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let text = manifest("greedy", "capabilities = [\"render-hints\"]");
    let mut mods = load(dir.path(), vec![Linked { locales: &[], manifest: text, entry: greedy }]);
    assert!(!mods.wants(Hook::VehicleSpawn), "the traffic hook was dropped");
    assert!(mods.problems().iter().any(|p| p.to_string().contains("vehicle_spawn")));
    let world = World::default();
    let hint = |hint| Command::Camera(CameraCommand::SetRenderHint(hint));
    assert_eq!(
        month(&mut mods, &world),
        [hint(RenderHint::TexturePoolMb(4096)), hint(RenderHint::ZoomLodBias(-1))],
        "no funds capability, no deposit: only the clamped hints are owed to the game"
    );
    let hints = mods.render_hints();
    assert_eq!(hints.get(RenderHintKind::TexturePoolMb), Some(RenderHint::TexturePoolMb(4096)));
    assert_eq!(hints.get(RenderHintKind::ZoomLodBias), Some(RenderHint::ZoomLodBias(-1)));
    assert_eq!(hints.get(RenderHintKind::VehicleFadeDistance), None, "NaN is dropped");
    assert_eq!(hints.set_by(RenderHintKind::TexturePoolMb).map(ModId::as_str), Some("greedy"));
    assert_eq!(hints.revision(), 2);
    assert_eq!(*world.hints.borrow(), [RenderHint::TexturePoolMb(4096), RenderHint::ZoomLodBias(-1)]);
    let log = mods.log_lines("greedy");
    assert!(log.iter().any(|line| line.contains("\"funds\"")), "{log:?}");
    assert!(log.iter().any(|line| line.contains("not a number")), "{log:?}");
}

/// A manifest without `capabilities` is granted nothing: no deposits, no traffic hooks, no render hints.
#[test]
fn a_manifest_without_capabilities_allows_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![Linked { locales: &[], manifest: manifest("greedy", ""), entry: greedy }]);
    assert!(!mods.wants(Hook::VehicleSpawn));
    let world = World::default();
    assert!(month(&mut mods, &world).is_empty());
    assert_eq!(mods.render_hints().get(RenderHintKind::TexturePoolMb), None);
}

/// Without `render-hints` in a listed set, no hint reaches the store or the world.
#[test]
fn a_render_hint_without_the_capability_is_dropped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let text = manifest("greedy", "capabilities = [\"funds\", \"traffic\"]");
    let mut mods = load(dir.path(), vec![Linked { locales: &[], manifest: text, entry: greedy }]);
    let world = World::default();
    assert_eq!(month(&mut mods, &world), [Command::Economy(EconomyCommand::Deposit(Money(5)))]);
    assert_eq!(mods.render_hints().iter().count(), 0);
    assert!(world.hints.borrow().is_empty());
    assert!(mods.log_lines("greedy").iter().any(|line| line.contains("\"render-hints\"")));
}

/// A manifest at API 1.3 with `extra` (the `[[interfaces]]` rows and the dependencies they ride on).
fn with_interfaces(extra: &str) -> Result<av_mods::Manifest, av_mods::ManifestError> {
    let text = format!(
        "id = \"user\"\nname = \"user\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    av_mods::Manifest::parse(&text)
}

/// The field a manifest error of the `InvalidRequirement` kind names.
fn failing_field(parsed: Result<av_mods::Manifest, av_mods::ManifestError>) -> String {
    match parsed {
        Err(av_mods::ManifestError::InvalidRequirement { field, .. }) => field,
        other => panic!("expected an invalid field, got {other:?}"),
    }
}

/// Behaviour: a `uses` row of `[[interfaces]]` with no `[dependencies]` entry to provide it is a manifest error, and
/// so is one whose `optional` no dependency shares; with a dependency of the same flag it parses, the rows kept in
/// order with their name, major and role.
/// Why: 6.3a: an interface is only ever used through a dependency (it orders the provider first and names who
/// provides it), so a `uses` row with none could never resolve.
#[test]
fn uses_without_a_dependency_is_a_manifest_error() {
    assert_eq!(failing_field(with_interfaces("[[interfaces]]\nuses = \"transit.fares@1\"")), "interfaces.uses");
    let optional_only =
        "[dependencies.lib]\nversion = \"1\"\noptional = true\n[[interfaces]]\nuses = \"transit.fares@1\"";
    assert_eq!(failing_field(with_interfaces(optional_only)), "interfaces.uses", "a required use needs a required one");

    let text = "[dependencies]\nlib = \"1\"\n[[interfaces]]\nprovides = \"transit.stops@3\"\n[[interfaces]]\nuses = \"transit.fares@1\"";
    let manifest = with_interfaces(text).expect("a use backed by a dependency parses");
    let rows: Vec<(String, u16, av_mods::InterfaceRole)> =
        manifest.interfaces.iter().map(|row| (row.name.clone(), row.major, row.role)).collect();
    assert_eq!(
        rows,
        [
            ("transit.stops".to_owned(), 3, av_mods::InterfaceRole::Provides),
            ("transit.fares".to_owned(), 1, av_mods::InterfaceRole::Uses { optional: false }),
        ]
    );
}

/// Behaviour: the other `[[interfaces]]` rules: a row names exactly one of `provides` or `uses`, `optional` only on a
/// `uses` row, `<name>@<major>` with a `u16` major, no interface listed twice, and only from API 1.3.
/// Why: 6.3a: a typo or a contradiction is refused when the manifest is read, not found at run time.
#[test]
fn interface_rows_are_checked_when_the_manifest_is_read() {
    let dep = "[dependencies]\nlib = \"1\"\n";
    for (extra, field) in [
        ("[[interfaces]]\nprovides = \"a@1\"\nuses = \"b@1\"", "interfaces"),
        ("[[interfaces]]\noptional = true", "interfaces"),
        ("[[interfaces]]\nprovides = \"a@1\"\noptional = false", "interfaces.optional"),
        ("[[interfaces]]\nprovides = \"Transit@1\"", "interfaces.provides"),
        ("[[interfaces]]\nprovides = \"a@70000\"", "interfaces.provides"),
        ("[[interfaces]]\nprovides = \"a\"", "interfaces.provides"),
        ("[[interfaces]]\nprovides = \"a@1\"\n[[interfaces]]\nuses = \"a@1\"", "interfaces.uses"),
    ] {
        assert_eq!(failing_field(with_interfaces(&format!("{dep}{extra}"))), field, "{extra}");
    }
    let old = "id = \"user\"\nname = \"user\"\nversion = \"1.0.0\"\napi = \"1.2\"\nkind = \"native\"\n\
               [[interfaces]]\nprovides = \"a@1\"\n[native]\nbuild = \"test\"\n";
    assert!(matches!(av_mods::Manifest::parse(old), Err(av_mods::ManifestError::KeyNeedsApi { .. })));
}
