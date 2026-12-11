//! Live changes beyond the plain toggle (`runtime/live.rs`): the control queue drained with no city open, what a
//! lifecycle notice sees and queues with no city, repeated and invalid requests, dependencies brought on and taken
//! off together, content mods that only change at the next start, and a choices file that cannot be written. This
//! exists only in Avenue, since the original game has no mods.

use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION};
use av_mods::{Linked, ModControl, ModError, ModKind, ModStatus, Mods, Timing, ToggleMode};
use avenue_mod_api::{
    CellXZ, Command, Date, Hook, Hooks, MonthEvent, ObjRef, Registrar, SettingValue, SimHost, UiCommand,
};
use zip::write::SimpleFileOptions;

use super::support::{
    ALL_CAPABILITIES, Recorder, deposit, entry, load, load_trusting, native, note, orders, paths, take_journal,
};

/// Journals its lifecycle as `<tag> <hook>`, deposits 1 on `Enabled` and 2 on `Disabling`, and on `Enabled` journals
/// what it reads of the world.
#[derive(Default)]
struct Life<const TAG: char>;

impl<const TAG: char> Hooks for Life<TAG> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Enabled);
        r.subscribe(Hook::Disabling);
        r.subscribe(Hook::SettingsChanged);
    }
    fn enabled(&self, host: &mut dyn SimHost) {
        note(format!("{TAG} enabled"));
        note(format!(
            "{TAG} sees {:?} {} {} {:?} {:?} {:?}",
            host.date(),
            host.funds(),
            host.residential_population(),
            host.city_cells(),
            host.zone_at(CellXZ { x: 1, z: 1 }),
            host.attachment(avenue_mod_api::Holder::Lot(ObjRef::from_raw(1)), "none"),
        ));
        host.command(deposit(1));
    }
    fn disabling(&self, host: &mut dyn SimHost) {
        note(format!("{TAG} disabling"));
        host.command(deposit(2));
    }
    fn settings_changed(&self, _host: &mut dyn SimHost) {
        note(format!("{TAG} settings"));
    }
}

fn probe() -> Linked {
    Linked { locales: &[], manifest: native("probe", ALL_CAPABILITIES, ""), entry: entry::<Life<'p'>> }
}

/// `base` and `addon`, which depends on it.
fn base_and_addon() -> Vec<Linked> {
    vec![
        Linked { locales: &[], manifest: native("base", ALL_CAPABILITIES, ""), entry: entry::<Life<'b'>> },
        Linked {
            locales: &[],
            manifest: native("addon", ALL_CAPABILITIES, "[dependencies]\nbase = \"^1.0\"\n"),
            entry: entry::<Life<'a'>>,
        },
    ]
}

/// Writes a content mod's package (a manifest and one content file); `extra` goes at the end of the manifest.
fn content_package(dir: &Path, id: &str, extra: &str) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n\
         capabilities = {ALL_CAPABILITIES}\n{extra}"
    );
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(MANIFEST_FILE, SimpleFileOptions::default()).expect("start");
    zip.write_all(manifest.as_bytes()).expect("write");
    zip.start_file("content/lots.dat", SimpleFileOptions::default()).expect("start");
    zip.write_all(b"DBPF").expect("write");
    zip.finish().expect("finish");
}

fn problem_texts(mods: &Mods) -> Vec<String> {
    mods.problems().iter().map(ToString::to_string).collect()
}

/// Behaviour: every control request names the mod it is about, and code mods toggle live while content mods wait
/// for the next start.
#[test]
fn every_control_request_names_its_mod() {
    for control in [
        ModControl::Enable("a".into()),
        ModControl::Disable("a".into()),
        ModControl::Reload("a".into()),
        ModControl::SettingsChanged("a".into()),
    ] {
        assert_eq!(control.id(), "a", "{control:?}");
    }
    assert_eq!(ModKind::Wasm.toggle_mode(), ToggleMode::Live);
    assert_eq!(ModKind::Native.toggle_mode(), ToggleMode::Live);
    assert_eq!(ModKind::Content.toggle_mode(), ToggleMode::Restart);
}

/// Behaviour: a sender says whether its request was queued: yes while the host lives, no once it is gone, so a file
/// watch notices the game quit instead of queueing into nothing.
#[test]
fn a_sender_says_when_its_host_is_gone() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let sender = mods.control();
    let copy = sender.clone();
    assert!(sender.send(ModControl::Enable("probe".into())));
    drop(mods);
    assert!(!sender.send(ModControl::Enable("probe".into())));
    assert!(!copy.send(ModControl::Disable("probe".into())));
}

/// Behaviour: with no city open, `drain_control` applies every queued request in order and says how many: the mod
/// comes on, is told its settings changed, goes off; a request for a mod that is not installed is recorded and the
/// queue goes on.
#[test]
fn drain_control_applies_every_request_in_order_with_no_city() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let sender = mods.control();
    for control in [
        ModControl::Enable("probe".into()),
        ModControl::SettingsChanged("probe".into()),
        ModControl::Reload("missing".into()),
        ModControl::Disable("probe".into()),
        ModControl::SettingsChanged("probe".into()),
    ] {
        assert!(sender.send(control));
    }
    assert_eq!(mods.drain_control(), 5);
    assert_eq!(mods.drain_control(), 0, "the queue is empty");
    let journal = take_journal();
    let hooks: Vec<&str> = journal.iter().map(String::as_str).filter(|line| !line.contains(" sees ")).collect();
    assert_eq!(hooks, ["p enabled", "p settings", "p disabling"], "a mod that is off reads its file when enabled");
    assert!(!mods.is_running("probe"));
    assert!(problem_texts(&mods).iter().any(|text| text.contains("no mod \"missing\" is installed")));
}

/// Behaviour: a mod enabled with no city open reads an empty world (no date, funds, residents, cells, zone or record),
/// and the command its `Enabled` queued is dropped with a line in its log, not sent anywhere.
#[test]
fn a_mod_enabled_with_no_city_reads_an_empty_world_and_its_commands_are_dropped() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    mods.enable_live("probe").expect("it comes on");
    let journal = take_journal();
    assert_eq!(journal[0], "p enabled");
    let date = avenue_mod_api::Date::default();
    assert_eq!(journal[1], format!("p sees {date:?} §0 0 (0, 0) None None"));
    let log = mods.log_lines("probe").join("\n");
    assert!(log.contains("1 commands of a lifecycle notice were dropped: no city is open"), "{log}");
}

/// Behaviour: when a mod switched off with no city queued commands in `Disabling`, it is gone by the time they are
/// counted, so the drop is recorded in the host's problems under its id.
#[test]
fn commands_of_a_mod_disabled_with_no_city_are_recorded_as_a_problem() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &["probe"], Timing::Deterministic);
    mods.disable_live("probe").expect("it goes off");
    assert!(!mods.is_running("probe"));
    let texts = problem_texts(&mods);
    assert!(
        texts.contains(&"probe: 1 commands of a lifecycle notice were dropped: no city is open".to_owned()),
        "{texts:?}"
    );
}

/// Behaviour: with a city open, the `Disabling` and `Enabled` commands of a live toggle reach the queue, each with
/// its mod, in the order the notices ran.
#[test]
fn with_a_city_the_lifecycle_commands_of_a_toggle_reach_the_queue_in_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &["probe"], Timing::Deterministic);
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.disable_live_in(&world, "probe", &mut out).expect("it goes off");
    mods.enable_live_in(&world, "probe", &mut out).expect("it comes back");
    assert_eq!(orders(&out), [("probe", &deposit(2)), ("probe", &deposit(1))]);
    let journal = take_journal();
    assert_eq!(journal[0], "p disabling");
    assert_eq!(journal[1], "p enabled");
    assert!(journal[2].starts_with("p sees ") && journal[2].contains("§1000 0 (64, 64)"), "{}", journal[2]);
}

/// Behaviour: enabling a mod that already runs hands back its key and leaves it alone: no second `Enabled`, no new
/// load.
#[test]
fn enabling_a_running_mod_returns_its_key_and_sends_no_second_enabled() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let first = mods.enable_live("probe").expect("it comes on");
    let second = mods.enable_live("probe").expect("it is already on");
    assert_eq!(first, second);
    assert_eq!(mods.key_of("probe"), Some(first));
    assert_eq!(take_journal().iter().filter(|line| line.as_str() == "p enabled").count(), 1);
}

/// Behaviour: a request for an id no mod has is refused as unknown, whether the id is merely absent or not a valid id
/// at all, and a request repeated (as a file watch does) is recorded once.
#[test]
fn an_unknown_or_invalid_id_is_refused_and_recorded_once() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    for _ in 0..3 {
        assert!(matches!(mods.enable_live("ghost"), Err(ModError::UnknownMod(id)) if id == "ghost"));
    }
    let ghosts = problem_texts(&mods).iter().filter(|text| text.contains("ghost")).count();
    assert_eq!(ghosts, 1, "{:?}", mods.problems());
    assert!(matches!(mods.disable_live("Not An Id!"), Err(ModError::UnknownMod(_))));
    assert!(mods.problems().iter().any(|problem| matches!(problem, ModError::UnknownMod(id) if id == "Not An Id!")));
}

/// Behaviour: reloading a mod that is not loaded is refused with the advice to enable it; the failure goes to the
/// host's problems and nothing comes on.
#[test]
fn reloading_a_mod_that_is_not_loaded_asks_to_enable_it_instead() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let error = mods.reload_live("probe").expect_err("it is off");
    assert!(error.to_string().contains("it is not loaded; enable it instead"), "{error}");
    assert!(!mods.is_running("probe"));
    assert!(take_journal().is_empty());
    let texts = problem_texts(&mods);
    assert!(texts.iter().any(|text| text.contains("the reload failed, the running instance is kept")), "{texts:?}");
}

/// Behaviour: a live reload of a native mod swaps the load: the old one gets `Disabling`, the new one `Enabled`, it
/// keeps its log, and its key changes.
#[test]
fn a_live_reload_swaps_the_load_and_keeps_its_log() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &["probe"], Timing::Deterministic);
    let old = mods.key_of("probe").expect("loaded");
    mods.log_for("probe", "before the reload".to_owned());
    let new = mods.reload_live("probe").expect("it reloads");
    assert_ne!(old, new);
    assert!(mods.is_running("probe"));
    let hooks: Vec<String> = take_journal().into_iter().filter(|line| !line.contains(" sees ")).collect();
    assert_eq!(hooks, ["p disabling", "p enabled"]);
    assert!(mods.log_lines("probe").contains(&"before the reload"));
}

/// Behaviour: switching a dependency off takes its running dependents off first (last-loaded first) and keeps their
/// choice on; enabling the dependent alone brings the dependency on first, then the dependent once.
#[test]
fn a_dependency_goes_off_with_its_dependents_and_a_dependent_brings_it_back() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), base_and_addon(), &["base", "addon"], Timing::Deterministic);
    assert_eq!(mods.load_order().iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), ["base", "addon"]);
    mods.disable_live("base").expect("base goes off");
    assert!(!mods.is_running("base") && !mods.is_running("addon"));
    let addon = mods.rows().into_iter().find(|row| row.id.as_str() == "addon").expect("its row");
    assert!(addon.enabled, "the dependent's choice stays on");
    assert!(!matches!(addon.status, ModStatus::Loaded(_)));
    assert_eq!(take_journal(), ["a disabling", "b disabling"]);
    mods.enable_live("addon").expect("addon comes back with base");
    assert!(mods.is_running("base") && mods.is_running("addon"));
    let hooks: Vec<String> = take_journal().into_iter().filter(|line| !line.contains(" sees ")).collect();
    assert_eq!(hooks, ["b enabled", "a enabled"]);
}

/// Behaviour: a dependent cannot come on when its dependency cannot (here: a native dependency the player never
/// trusted); the refusal names the dependency and nothing comes on.
#[test]
fn a_dependent_whose_dependency_cannot_come_on_stays_off() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_trusting(dir.path(), base_and_addon(), &[], &["addon"], Timing::Deterministic);
    let error = mods.enable_live("addon").expect_err("base is not trusted");
    assert!(error.to_string().contains("its dependency base could not be enabled"), "{error}");
    assert!(!mods.is_running("base") && !mods.is_running("addon"));
    assert!(take_journal().is_empty());
}

/// Behaviour: a content mod's files were mounted at start, so it is neither disabled nor reloaded live (one without
/// shaders); both requests are refused and it stays loaded.
#[test]
fn a_content_mod_is_neither_disabled_nor_reloaded_live() {
    let dir = tempfile::tempdir().expect("a temp folder");
    content_package(dir.path(), "lots", "");
    let mut mods = load(dir.path(), vec![], &["lots"], Timing::Deterministic);
    assert!(mods.load_order().iter().any(|id| id.as_str() == "lots"));
    let error = mods.disable_live("lots").expect_err("content waits for a restart");
    assert!(error.to_string().contains("a content mod is disabled at the next start"), "{error}");
    let error = mods.reload_live("lots").expect_err("content waits for a restart");
    assert!(error.to_string().contains("a content mod is reloaded at the next start"), "{error}");
    assert!(mods.load_order().iter().any(|id| id.as_str() == "lots"), "it is still loaded");
}

/// Behaviour: a code mod that a running content mod depends on cannot go off live, since the content mod would stay
/// mounted without it; the refusal names the content mod and the code mod keeps running.
#[test]
fn a_code_mod_a_running_content_mod_needs_cannot_go_off_live() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    content_package(dir.path(), "lots", "[dependencies]\nbase = \"^1.0\"\n");
    let linked =
        vec![Linked { locales: &[], manifest: native("base", ALL_CAPABILITIES, ""), entry: entry::<Life<'b'>> }];
    let mut mods = load(dir.path(), linked, &["base", "lots"], Timing::Deterministic);
    let error = mods.disable_live("base").expect_err("lots needs it");
    assert!(error.to_string().contains("lots depends on it and goes off only at the next start"), "{error}");
    assert!(mods.is_running("base"));
    assert!(take_journal().is_empty(), "no Disabling was sent");
}

/// Behaviour: when the choices file cannot be written, the live change still stands and the write failure is
/// recorded for the Mods screen.
#[test]
fn a_choices_file_that_cannot_be_written_is_recorded_but_the_change_stands() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let settings = paths(dir.path()).settings_dir;
    std::fs::remove_dir_all(&settings).expect("the folder goes");
    std::fs::write(&settings, b"a file where the folder was").expect("the file is written");
    assert!(mods.problems().is_empty());
    mods.enable_live("probe").expect("it comes on");
    assert!(mods.is_running("probe"));
    let texts = problem_texts(&mods);
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert!(texts[0].starts_with(&settings.display().to_string()), "the choices folder is named: {texts:?}");
}

/// Behaviour: a settings-changed request for a mod that is off does nothing (it reads its file when enabled); for a
/// running mod it reaches `settings_changed`.
#[test]
fn a_settings_change_reaches_only_a_running_mod() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![probe()], &[], Timing::Deterministic);
    let world = Recorder::default();
    let mut out = Vec::new();
    assert!(mods.control().send(ModControl::SettingsChanged("probe".into())));
    assert_eq!(mods.drain_control_in(&world, &mut out), 1);
    assert!(take_journal().is_empty());
    mods.enable_live_in(&world, "probe", &mut out).expect("it comes on");
    take_journal();
    assert!(mods.control().send(ModControl::SettingsChanged("probe".into())));
    assert_eq!(mods.drain_control_in(&world, &mut out), 1);
    assert_eq!(take_journal(), ["p settings"]);
    assert!(out.iter().all(|order| matches!(order.command, Command::Economy(_))));
}

/// Sets its `speed` setting to 7 on the month, and journals `settings_changed`.
#[derive(Default)]
struct Tuner;

impl Hooks for Tuner {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::SettingsChanged);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Ui(UiCommand::SetSetting { key: "speed".to_owned(), value: SettingValue::Int(7) }));
    }
    fn settings_changed(&self, _host: &mut dyn SimHost) {
        note("t settings");
    }
}

/// Behaviour: a file event that arrives while the player's in-game change is not saved yet leaves that change in
/// place (and does not tell the mod its settings changed); once the change is saved, the next file event reads the
/// file again as usual. Why: the event is for an older version of the file, and reading it would put the old value
/// back over the newer one, which the next save then wrote to disk.
#[test]
fn a_file_event_does_not_clobber_an_unsaved_in_game_change() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifest =
        native("tuner", ALL_CAPABILITIES, "[settings.speed]\nkind = \"int\"\ndefault = 1\nmin = 0\nmax = 10\n");
    let settings_file = paths(dir.path()).settings_dir.join("tuner.toml");
    std::fs::create_dir_all(paths(dir.path()).settings_dir).expect("the folder is made");
    std::fs::write(&settings_file, "speed = 3\n").expect("the launcher wrote the file");
    let mut mods = load(
        dir.path(),
        vec![Linked { locales: &[], manifest, entry: entry::<Tuner> }],
        &["tuner"],
        Timing::Deterministic,
    );
    assert_eq!(mods.setting_of("tuner", "speed"), Some(SettingValue::Int(3)), "the file is read at load");

    let world = Recorder::default();
    let mut out = Vec::new();
    mods.month(&world, &mut MonthEvent { date: Date::default() }, &mut out);
    assert_eq!(mods.setting_of("tuner", "speed"), Some(SettingValue::Int(7)));
    assert_eq!(mods.dirty_settings().len(), 1);

    take_journal();
    assert!(mods.control().send(ModControl::SettingsChanged("tuner".into())));
    assert_eq!(mods.drain_control_in(&world, &mut out), 1);
    assert_eq!(mods.setting_of("tuner", "speed"), Some(SettingValue::Int(7)), "the unsaved change wins");
    assert_eq!(mods.dirty_settings().len(), 1, "and it is still waiting to be saved");
    assert!(take_journal().is_empty(), "nothing changed for the mod");

    assert_eq!(mods.persist_settings().len(), 1);
    assert_eq!(std::fs::read_to_string(&settings_file).expect("saved"), "speed = 7\n");
    std::fs::write(&settings_file, "speed = 9\n").expect("the launcher writes again");
    assert!(mods.control().send(ModControl::SettingsChanged("tuner".into())));
    assert_eq!(mods.drain_control_in(&world, &mut out), 1);
    assert_eq!(mods.setting_of("tuner", "speed"), Some(SettingValue::Int(9)), "a saved state reads the file");
    assert_eq!(take_journal(), ["t settings"]);
}
