//! Dependencies that pin settings (`[dependencies.<id>] settings = { ... }`) through the host: enabling the dependent
//! brings the dependency on, the dependency's hooks read the pinned values whatever its settings file says, the pins
//! are locked and reported, and turning the dependency off turns the dependent off. These rules of the mod host exist
//! only in Avenue: the original game has no mods.

use std::path::Path;

use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ManifestError, ModError, ModPaths, ModStatus, Mods, SettingError,
    SkipReason, Timing, WorldView, run_inline,
};
use avenue_mod_api::UiCommand;
use avenue_mod_api::{API, Command, Date, Hook, Hooks, MonthEvent, NativeMod, Registrar, SettingValue, SimHost};

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> avenue_mod_api::Money {
        avenue_mod_api::Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
        None
    }
    fn saved_id(&self, object: avenue_mod_api::ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

/// The dependency: logs what its `fix` setting reads on every month and every `settings_changed`, and on the month
/// tries to turn `fix` off itself.
struct Fixes;

impl Hooks for Fixes {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::SettingsChanged);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.log(&format!("month fix={:?}", host.setting("fix")));
        host.command(Command::Ui(UiCommand::SetSetting { key: "fix".to_owned(), value: SettingValue::Bool(false) }));
    }

    fn settings_changed(&self, host: &mut dyn SimHost) {
        host.log(&format!("changed fix={:?}", host.setting("fix")));
    }
}

/// A dependent: no code of its own beyond loading.
struct Quiet;

impl Hooks for Quiet {
    fn register(&self, _r: &mut dyn Registrar) {}
}

/// A dependency that logs its `count` on every month and then raises it by one itself.
struct Tally;

impl Hooks for Tally {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let count = match host.setting("count") {
            Some(SettingValue::Int(count)) => count,
            other => panic!("count reads {other:?}"),
        };
        host.log(&format!("month count={count}"));
        host.command(Command::Ui(UiCommand::SetSetting {
            key: "count".to_owned(),
            value: SettingValue::Int(count + 1),
        }));
    }
}

fn tally_mod() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Tally) } }
}

fn fixes_mod() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Fixes) } }
}

fn quiet_mod() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Quiet) } }
}

fn manifest(id: &str, extra: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

const FIXES: &str =
    "[settings.fix]\nkind = \"bool\"\ndefault = false\n[settings.count]\nkind = \"int\"\ndefault = 1\nmin = 0\nmax = 9";

fn pinning(id: &str, fix: &str) -> &'static str {
    manifest(id, &format!("[dependencies.fixes]\nversion = \"^1\"\nsettings = {{ fix = {fix} }}"))
}

fn paths(dir: &Path) -> ModPaths {
    ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") }
}

/// Saves the choices with `enabled` on and every mod of `manifests` trusted, writes the player's `fixes.toml` with
/// `fix = false`, and loads.
fn start(dir: &Path, manifests: &[&'static str], enabled: &[&str]) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let store = ChoiceStore::in_folder(&paths.settings_dir);
    let mut choices = Choices::default();
    for text in manifests {
        let parsed = av_mods::Manifest::parse(text).expect("a valid manifest");
        choices.set_trusted(parsed.trust_key(), true);
    }
    for id in enabled {
        choices.set_enabled(av_mods::ModId::new(*id).expect("a valid id"), true);
    }
    store.save(&choices).expect("choices are saved");
    std::fs::write(paths.settings_dir.join("fixes.toml"), "fix = false\ncount = 1\n").expect("settings are saved");
    restart(dir, manifests)
}

/// Loads with the choices on disk, as a new start of the game.
fn restart(dir: &Path, manifests: &[&'static str]) -> Mods {
    let linked = manifests
        .iter()
        .map(|&manifest| {
            let entry = if manifest.contains("id = \"fixes\"") {
                fixes_mod
            } else if manifest.contains("id = \"tally\"") {
                tally_mod
            } else {
                quiet_mod
            };
            Linked { locales: &[], manifest, entry }
        })
        .collect();
    Mods::load(LoadOptions {
        paths: Some(paths(dir)),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn saved_choices(dir: &Path) -> Choices {
    ChoiceStore::in_folder(&paths(dir).settings_dir).load().expect("choices are read")
}

fn saved_settings(dir: &Path) -> String {
    std::fs::read_to_string(paths(dir).settings_dir.join("fixes.toml")).expect("settings are read")
}

fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("a row").status
}

fn fixes_log(mods: &Mods) -> Vec<String> {
    mods.log_lines("fixes").iter().map(|line| (*line).to_owned()).collect()
}

/// Behaviour: ticking a dependent on the Mods screen also saves its dependency on; at the next start the
/// dependency's hooks read the pinned `fix = true` though its settings file says `false`, the host reports the pin
/// and who holds it, and the file keeps the player's `false`. Why: rules 1 and 2 of the pins (nam turns
/// `dep_a` on with the fixes it needs); the player's own choice comes back when the dependent goes.
#[test]
fn enabling_a_dependent_enables_its_dependency_and_pins_its_settings() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &[]);
    mods.set_enabled("pinner", true).expect("the choice is saved");
    let choices = saved_choices(dir.path());
    assert!(choices.is_enabled("pinner") && choices.is_enabled("fixes"));

    let mut mods = restart(dir.path(), &manifests);
    assert!(mods.is_running("fixes") && mods.is_running("pinner"), "{:?}", mods.problems());
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(true)));
    let pins = mods.pins_of("fixes");
    assert_eq!(pins.len(), 1);
    assert_eq!(pins["fix"].by.iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), ["pinner"]);
    let shown = mods.effective_settings("fixes").expect("fixes is loaded");
    assert_eq!(shown.get("fix"), Some(&SettingValue::Bool(true)));
    assert_eq!(shown.get("count"), Some(&SettingValue::Int(1)));
    let page = mods.settings_page("fixes").expect("a page");
    assert!(format!("{page:?}").contains("Bool(true)"), "{page:?}");

    month(&mut mods);
    mods.persist_settings();
    let log = fixes_log(&mods);
    assert_eq!(log[0], "month fix=Some(Bool(true))");
    assert!(log[1].contains("SetSetting fix was dropped") && log[1].contains("pinned by pinner"), "{log:?}");
    assert_eq!(saved_settings(dir.path()), "fix = false\ncount = 1\n");
}

/// Behaviour: a pinned setting is refused on the settings page, naming who pins it; another setting of the mod still
/// saves, and the file keeps the player's value of the pinned one. Why: rule 2 of the pins; the lock is the host's,
/// so the in-game page and the launcher cannot disagree with what the mod reads.
#[test]
fn a_pinned_setting_is_refused_on_the_settings_page() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &["fixes", "pinner"]);
    let mut out = Vec::new();
    let refused = mods.edit_setting(&World, "fixes", "fix", SettingValue::Bool(false), &mut out);
    assert!(
        matches!(&refused, Err(ModError::Setting { source: SettingError::Pinned { key, by }, .. }) if key == "fix" && by == "pinner"),
        "{refused:?}"
    );
    mods.edit_setting(&World, "fixes", "count", SettingValue::Int(4), &mut out).expect("count is not pinned");
    assert_eq!(saved_settings(dir.path()), "fix = false\ncount = 4\n");
    assert_eq!(fixes_log(&mods), ["changed fix=Some(Bool(true))"]);
}

/// Behaviour: a dependent that pins a value the dependency's manifest does not allow is not loaded: its row shows the
/// manifest error and the problems list has it under the dependent; the dependency loads with the player's value.
/// Why: rule 3 of the pins.
#[test]
fn a_pin_the_dependency_does_not_allow_is_a_manifest_error_of_the_dependent() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "3")];
    let mods = start(dir.path(), &manifests, &["fixes", "pinner"]);
    assert!(mods.is_running("fixes") && !mods.is_running("pinner"));
    assert!(matches!(status(&mods, "pinner"), ModStatus::Skipped(SkipReason::BadPin(ManifestError::Pin { .. }))));
    assert!(
        mods.problems()
            .iter()
            .any(|problem| matches!(problem, ModError::Manifest { origin, source: ManifestError::Pin { .. } } if origin == "pinner"))
    );
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(false)));
    assert!(mods.pins_of("fixes").is_empty());
}

/// Behaviour: two enabled mods pinning `fix` to different values: the later in the load order is not loaded and its
/// row names the earlier one; the earlier one's pin holds. Why: rule 4 of the pins.
#[test]
fn a_mod_pinning_against_an_earlier_pin_is_not_loaded() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true"), pinning("zz_pinner", "false")];
    let mods = start(dir.path(), &manifests, &["fixes", "pinner", "zz_pinner"]);
    assert!(mods.is_running("pinner") && !mods.is_running("zz_pinner"));
    let ModStatus::Skipped(reason) = status(&mods, "zz_pinner") else { panic!("zz_pinner is skipped") };
    assert_eq!(reason.to_string(), "pins fixes's setting fix to another value than pinner does");
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(true)));
}

/// Behaviour: enabling a dependent live enables its dependency live first and saves both choices; the dependency
/// reads the pin from then on. Why: rule 1 of the pins on the live path (a code mod is toggled without a restart).
#[test]
fn enabling_a_dependent_live_brings_its_dependency_with_its_pins() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &[]);
    mods.enable_live("pinner").expect("enabled live");
    assert!(mods.is_running("fixes") && mods.is_running("pinner"));
    assert_eq!(mods.load_order().iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), ["fixes", "pinner"]);
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(true)));
    let choices = saved_choices(dir.path());
    assert!(choices.is_enabled("pinner") && choices.is_enabled("fixes"));
}

/// Behaviour: turning the dependent off live releases its pins: the dependency is told through `settings_changed`
/// and reads the player's value again. Why: a pin holds only while the mod that pins is on.
#[test]
fn turning_the_dependent_off_releases_its_pins() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &["fixes", "pinner"]);
    mods.disable_live("pinner").expect("disabled live");
    assert!(mods.is_running("fixes"));
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(false)));
    assert!(mods.pins_of("fixes").is_empty());
    assert_eq!(fixes_log(&mods), ["changed fix=Some(Bool(false))"]);
}

/// Behaviour: turning the dependency off, live or for the next start, turns its dependent off: the dependent's
/// choice stays on and its row says it needs the dependency. Why: rule 5 of the pins; the dependent comes back with
/// its dependency.
#[test]
fn turning_the_dependency_off_turns_the_dependent_off() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &["fixes", "pinner"]);
    mods.disable_live("fixes").expect("disabled live");
    assert!(!mods.is_running("fixes") && !mods.is_running("pinner"));
    let ModStatus::Skipped(reason) = status(&mods, "pinner") else { panic!("pinner is skipped") };
    assert_eq!(reason.to_string(), "needs fixes, which is not enabled");
    let choices = saved_choices(dir.path());
    assert!(!choices.is_enabled("fixes") && choices.is_enabled("pinner"));

    let mods = restart(dir.path(), &manifests);
    assert!(!mods.is_running("pinner"));
    assert!(matches!(status(&mods, "pinner"), ModStatus::Skipped(SkipReason::DependencyNotEnabled { .. })));
}

/// Behaviour: turning the dependency off live turns its dependent off; turning the dependency back on live brings the
/// dependent back (its choice stayed on), after the dependency in the load order, with its pins held again. Why: rule
/// 5 of the pins; the dependent comes back with its dependency, as at a start with both enabled.
#[test]
fn turning_the_dependency_back_on_live_brings_its_dependent_back_with_its_pins() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES), pinning("pinner", "true")];
    let mut mods = start(dir.path(), &manifests, &["fixes", "pinner"]);
    mods.disable_live("fixes").expect("disabled live");
    assert!(!mods.is_running("fixes") && !mods.is_running("pinner"));

    mods.enable_live("fixes").expect("enabled live");
    assert!(mods.is_running("fixes") && mods.is_running("pinner"), "{:?}", mods.problems());
    assert_eq!(mods.load_order().iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), ["fixes", "pinner"]);
    assert_eq!(mods.setting_of("fixes", "fix"), Some(SettingValue::Bool(true)));
    assert_eq!(mods.pins_of("fixes")["fix"].holders(), "pinner");
    assert!(matches!(status(&mods, "pinner"), ModStatus::Loaded(_)));
    assert!(!mods.needs_restart(), "nothing waits for a restart");
}

/// Writes a package `<id>.<ext>` in the mods folder with `manifest` and, for a wasm mod, `code`.
fn pack(dir: &Path, id: &str, manifest: &str, code: Option<&[u8]>) {
    use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
    use std::io::Write;
    let path = paths(dir).mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).expect("create"));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(MANIFEST_FILE, options).expect("start");
    zip.write_all(manifest.as_bytes()).expect("write");
    if let Some(code) = code {
        zip.start_file(WASM_FILE, options).expect("start");
        zip.write_all(code).expect("write");
    }
    zip.finish().expect("finish");
}

/// Behaviour: a content mod that depends on a code mod turned on live cannot come on live (its files are mounted at
/// start): its row reports that it waits for a restart. Why: the screen must not show a dependent as off for good when
/// the next start loads it.
#[test]
fn a_content_dependent_of_a_dependency_turned_on_live_waits_for_a_restart() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES)];
    std::fs::create_dir_all(paths(dir.path()).mods_dir).expect("the folder is made");
    pack(
        dir.path(),
        "lots",
        "id = \"lots\"\nname = \"lots\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[dependencies]\nfixes = \"^1\"\n",
        None,
    );
    let mut mods = start(dir.path(), &manifests, &["lots"]);
    assert!(!mods.is_running("lots"));
    assert!(!mods.needs_restart_for("lots"));

    mods.enable_live("fixes").expect("enabled live");
    assert!(mods.is_running("fixes") && !mods.is_running("lots"));
    assert!(mods.needs_restart_for("lots"), "the content dependent loads at the next start");
    assert!(mods.needs_restart());

    let mods = restart(dir.path(), &manifests);
    assert!(mods.is_running("lots"));
}

fn wasm_pinner(count: u32) -> String {
    format!(
        "id = \"wpin\"\nname = \"wpin\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[dependencies.fixes]\nversion = \"^1\"\nsettings = {{ count = {count} }}\n"
    )
}

/// Behaviour: a live reload of a wasm mod reads its new manifest's `[dependencies]` pins: the dependency reads the new
/// pinned value at once and is told through `settings_changed`. Why: a reload applies the package on disk as a start
/// would; the pins are part of it.
#[test]
fn a_wasm_reload_reads_its_new_pins() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES)];
    std::fs::create_dir_all(paths(dir.path()).mods_dir).expect("the folder is made");
    let code = wat::parse_file("tests/fixtures/echo.wat").expect("valid text");
    pack(dir.path(), "wpin", &wasm_pinner(5), Some(&code));
    let mut mods = start(dir.path(), &manifests, &["fixes", "wpin"]);
    assert!(mods.is_running("wpin"), "{:?}", mods.problems());
    assert_eq!(mods.setting_of("fixes", "count"), Some(SettingValue::Int(5)));

    pack(dir.path(), "wpin", &wasm_pinner(7), Some(&code));
    mods.reload_live("wpin").expect("reloaded");
    assert_eq!(mods.setting_of("fixes", "count"), Some(SettingValue::Int(7)));
    assert_eq!(mods.pins_of("fixes")["count"].holders(), "wpin");
    assert_eq!(fixes_log(&mods), ["changed fix=Some(Bool(false))"]);
}

/// Behaviour: a wasm reload whose new pins the dependency does not allow is refused: the running load and its pins
/// stay. Why: a reload is all or nothing.
#[test]
fn a_wasm_reload_with_a_pin_that_does_not_fit_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifests = [manifest("fixes", FIXES)];
    std::fs::create_dir_all(paths(dir.path()).mods_dir).expect("the folder is made");
    let code = wat::parse_file("tests/fixtures/echo.wat").expect("valid text");
    pack(dir.path(), "wpin", &wasm_pinner(5), Some(&code));
    let mut mods = start(dir.path(), &manifests, &["fixes", "wpin"]);

    pack(dir.path(), "wpin", &wasm_pinner(99), Some(&code));
    assert!(mods.reload_live("wpin").is_err());
    assert!(mods.is_running("wpin"));
    assert_eq!(mods.setting_of("fixes", "count"), Some(SettingValue::Int(5)));
}

/// Behaviour: a pinned dependency that changes one of its settings no dependent pins reads the new value at its next
/// hook, with the pinned one still over it. Why: the values a pinned mod reads are kept ready with the pins laid over
/// them, so they must be rebuilt on every change of the player's values, not only of the pins.
#[test]
fn a_pinned_mod_reads_its_own_change_of_an_unpinned_setting() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let tally = manifest("tally", FIXES);
    let holder = manifest("holder", "[dependencies.tally]\nversion = \"^1\"\nsettings = { fix = true }");
    let mut mods = start(dir.path(), &[tally, holder], &["tally", "holder"]);
    assert!(mods.is_running("tally") && mods.is_running("holder"), "{:?}", mods.problems());
    for _ in 0..3 {
        month(&mut mods);
    }
    let log: Vec<&str> = mods.log_lines("tally").into_iter().filter(|line| line.starts_with("month")).collect();
    assert_eq!(log, ["month count=1", "month count=2", "month count=3"]);
    assert_eq!(
        mods.effective_settings("tally").and_then(|values| values.get("fix").cloned()),
        Some(SettingValue::Bool(true))
    );
}
