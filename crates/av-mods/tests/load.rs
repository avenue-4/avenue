//! The load sequence: what loads, what is refused and why, and what a damaged setup leaves.

use std::path::Path;

use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModPaths, ModStatus, Mods, Refused, RunState, Timing,
    names, run_inline,
};
use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar};

const GOOD: &str = "id = \"good\"\nname = \"Good\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[native]\nbuild = \"test\"\n";
const NEXT: &str = "id = \"next\"\nname = \"Next\"\nversion = \"2.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[load]\nafter = [\"good\"]\n[native]\nbuild = \"test\"\n";
const BROKEN: &str = "id = \"broken\"\nname = \"Broken\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n[native]\nbuild = \"test\"\n";

struct Quiet;
impl Hooks for Quiet {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

struct Panics;
impl Hooks for Panics {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        panic!("no register for me");
    }
}

fn quiet() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Quiet) } }
}

fn panics() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Panics) } }
}

fn linked() -> Vec<Linked> {
    vec![
        Linked { locales: &[], manifest: GOOD, entry: quiet },
        Linked { locales: &[], manifest: NEXT, entry: quiet },
        Linked { locales: &[], manifest: BROKEN, entry: panics },
    ]
}

fn paths(dir: &Path) -> ModPaths {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    paths
}

/// Whether the player trusts a mod's build enough to run it.
#[derive(Clone, Copy)]
enum Trust {
    Trusted,
    Untrusted,
}

fn save_choices(paths: &ModPaths, enabled: &[(&str, &str)], trust: Trust) {
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), matches!(trust, Trust::Trusted));
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
}

fn load(paths: Option<ModPaths>, build: &str) -> Mods {
    Mods::load(LoadOptions {
        paths,
        linked: linked(),
        build: build.to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn status_of(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

#[test]
fn nothing_enabled_loads_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(Some(paths(dir.path())), "test");
    assert_eq!(mods.load_order(), [] as [av_mods::ModId; 0]);
    assert!(!mods.wants(Hook::Month));
}

#[test]
fn enabled_trusted_mods_load_in_order_and_subscribe() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_choices(&paths, &[("next", "2.0.0"), ("good", "1.0.0")], Trust::Trusted);
    let mods = load(Some(paths), "test");
    let order: Vec<String> = mods.load_order().iter().map(|id| id.as_str().to_owned()).collect();
    assert_eq!(order, ["good", "next"]);
    assert!(mods.wants(Hook::Month));
    assert_eq!(status_of(&mods, "good"), ModStatus::Loaded(RunState::Running));
}

#[test]
fn a_native_mod_the_player_did_not_trust_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_choices(&paths, &[("good", "1.0.0")], Trust::Untrusted);
    let mods = load(Some(paths), "test");
    assert_eq!(status_of(&mods, "good"), ModStatus::Refused(Refused::NeedsTrust));
    assert!(!mods.wants(Hook::Month));
}

#[test]
fn a_build_that_is_not_the_games_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_choices(&paths, &[("good", "1.0.0")], Trust::Trusted);
    let mods = load(Some(paths), "other");
    assert_eq!(status_of(&mods, "good"), ModStatus::Refused(Refused::BuildMismatch { wanted: "other".to_owned() }));
}

#[test]
fn a_register_that_panics_fails_the_mod_and_leaves_no_subscription() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_choices(&paths, &[("broken", "1.0.0")], Trust::Trusted);
    let mods = load(Some(paths), "test");
    assert_eq!(status_of(&mods, "broken"), ModStatus::Failed("no register for me".to_owned()));
    assert!(!mods.wants(Hook::Month));
    assert_eq!(mods.load_order(), [] as [av_mods::ModId; 0]);
}

#[test]
fn a_corrupt_choices_file_means_no_mod_and_a_problem() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    std::fs::write(paths.settings_dir.join(names::CHOICES_FILE), "this is [not toml").expect("written");
    let mods = load(Some(paths), "test");
    assert_eq!(mods.load_order(), [] as [av_mods::ModId; 0]);
    assert!(!mods.problems().is_empty());
}

#[test]
fn no_user_folder_means_no_mod_and_a_problem() {
    let mods = load(None, "test");
    assert_eq!(mods.load_order(), [] as [av_mods::ModId; 0]);
    assert!(mods.problems().iter().any(|problem| matches!(problem, ModError::NoUserFolder)));
}

#[test]
fn toggling_is_saved_at_once_and_asks_for_a_restart() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    let settings_dir = paths.settings_dir.clone();
    let mut mods = load(Some(paths), "test");
    assert!(!mods.needs_restart());
    mods.set_enabled("good", true).expect("the choice is saved");
    mods.set_trusted("good", true).expect("the choice is saved");
    assert!(mods.needs_restart());
    let saved = ChoiceStore::in_folder(&settings_dir).load().expect("the file reads back");
    assert!(saved.is_enabled("good"));
    assert!(saved.is_trusted("good@1.0.0"));
    assert!(matches!(mods.set_enabled("nobody", true), Err(ModError::UnknownMod(_))));
}

/// A native mod `id` at 1.0.0 with no capability, its `[dependencies]` lines given as written.
fn native_with_deps(id: &str, dependencies: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = []\n\
         [native]\nbuild = \"test\"\n{dependencies}"
    );
    Box::leak(text.into_boxed_str())
}

/// A library `base`, a mod `user` that needs it, `deep` that needs `user`, and `extra` that can do without `base`.
fn linked_family() -> Vec<Linked> {
    vec![
        Linked { locales: &[], manifest: native_with_deps("base", ""), entry: quiet },
        Linked { locales: &[], manifest: native_with_deps("user", "[dependencies]\nbase = \"^1\"\n"), entry: quiet },
        Linked { locales: &[], manifest: native_with_deps("deep", "[dependencies]\nuser = \"^1\"\n"), entry: quiet },
        Linked {
            locales: &[],
            manifest: native_with_deps("extra", "[dependencies.base]\nversion = \"^1\"\noptional = true\n"),
            entry: quiet,
        },
    ]
}

/// Enables every listed mod and trusts those marked so.
fn save_family_choices(paths: &ModPaths, mods: &[(&str, bool)]) {
    let mut choices = Choices::default();
    for (id, trusted) in mods {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), *trusted);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
}

fn load_family(paths: ModPaths) -> Mods {
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: linked_family(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// Behaviour: when a required dependency is refused at load (here: the player did not trust its native code), every
/// mod that needs it, directly or through another, stays off with the reason "needs base, which did not load", and
/// the load reports one problem per mod left off that names the mod, the dependency and why the dependency did not
/// load. A mod whose dependency on `base` is `optional = true` still loads. The dependency's own refusal is reported as
/// before. Why: Avenue-only (the original game has no mods); a dependent that runs without the mod it was written
/// against silently misbehaves: a mod relies on fixes of its dependency, and with the dependency refused they were off
/// without a word.
#[test]
fn a_dependency_that_does_not_load_keeps_its_dependents_off() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_family_choices(&paths, &[("base", false), ("user", true), ("deep", true), ("extra", true)]);
    let mods = load_family(paths);
    assert_eq!(status_of(&mods, "base"), ModStatus::Refused(Refused::NeedsTrust));
    let skipped = |dep: &str| {
        ModStatus::Skipped(av_mods::SkipReason::DependencySkipped { dep: ModId::new(dep).expect("a valid id") })
    };
    assert_eq!(status_of(&mods, "user"), skipped("base"), "a required dependency did not load");
    assert_eq!(status_of(&mods, "deep"), skipped("user"), "and the mod needing that one is off too");
    assert_eq!(status_of(&mods, "extra"), ModStatus::Loaded(RunState::Running), "an optional dependency");
    let order: Vec<String> = mods.load_order().iter().map(|id| id.as_str().to_owned()).collect();
    assert_eq!(order, ["extra"]);
    assert!(!mods.is_running("user") && !mods.is_running("deep"));
    let messages: Vec<String> = mods.problems().iter().map(ToString::to_string).collect();
    for (id, dep) in [("user", "base"), ("deep", "user")] {
        assert!(
            mods.problems().iter().any(|problem| matches!(
                problem,
                ModError::DependencyDown { id: got, dep: down, .. } if got.as_str() == id && down.as_str() == dep
            )),
            "no diagnostic for {id}: {messages:?}"
        );
    }
    let user = messages.iter().find(|m| m.starts_with("user:")).expect("the diagnostic of user");
    assert!(user.contains("base") && user.contains("trust"), "it says why base did not load: {user}");
}

/// Behaviour: with the dependency trusted the whole family loads, dependencies first, and nothing is reported.
/// Why: the check above must leave a working setup alone.
#[test]
fn a_dependency_that_loads_keeps_its_dependents_on() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    save_family_choices(&paths, &[("base", true), ("user", true), ("deep", true), ("extra", true)]);
    let mods = load_family(paths);
    let order: Vec<String> = mods.load_order().iter().map(|id| id.as_str().to_owned()).collect();
    assert_eq!(order, ["base", "extra", "user", "deep"]);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
}
