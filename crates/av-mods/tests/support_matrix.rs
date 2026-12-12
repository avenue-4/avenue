//! The support table of the API (`avenue_mod_api::support`) against the runtime: the hooks the load warns about are
//! the ones the table says never run, every hook the table says runs has a dispatch in the runtime, and a mod that
//! declares an operation the game never runs hears about it at load.

use std::path::{Path, PathBuf};

use av_mods::{ModId, ModWarning, Timing};
use avenue_mod_api::support::{OpId, Support, hook_support, site_support};
use avenue_mod_api::{DecisionSite, Hook, Hooks, Registrar};

use crate::support::{entry, load, native};

/// The capabilities every hook of the API needs between them.
const HOOK_CAPABILITIES: &str = "[\"traffic\", \"camera\", \"input\", \"sim-read\", \"sim-write\", \"ui\", \
                                 \"resources\", \"world-write\", \"networks\", \"transform-traffic-costs\"]";

#[derive(Default)]
struct Ready;
impl Hooks for Ready {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::WeekReady);
    }
}

#[derive(Default)]
struct Everything;
impl Hooks for Everything {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in Hook::ALL {
            r.subscribe(hook);
        }
    }
}

#[derive(Default)]
struct Decider;
impl Hooks for Decider {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::CursorType, DecisionSite::FerryCanPass]);
    }
}

fn warnings_of(mods: &av_mods::Mods, id: &str) -> Vec<ModWarning> {
    mods.warnings().iter().filter(|warning| warning_id(warning) == Some(id)).cloned().collect()
}

fn warning_id(warning: &ModWarning) -> Option<&str> {
    match warning {
        ModWarning::UnwiredHook { id, .. } | ModWarning::Unsupported { id, .. } => Some(id.as_str()),
        _ => None,
    }
}

/// Behaviour: a subscription to `WeekReady`, which the runtime does not dispatch, is kept and warned about at load;
/// `Month`, which runs, is not. Why: an author must hear that the hook their mod relies on never fires.
#[test]
fn an_unwired_subscription_warns_at_load() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = av_mods::Linked { locales: &[], manifest: native("ready", "[]", ""), entry: entry::<Ready> };
    let mods = load(dir.path(), vec![linked], &["ready"], Timing::Play);
    let id = ModId::new("ready").expect("a valid id");
    assert_eq!(warnings_of(&mods, "ready"), [ModWarning::UnwiredHook { id, hook: Hook::WeekReady }]);
    assert!(mods.wants(Hook::WeekReady), "the subscription stands");
}

/// Behaviour: `DayReady` counts as wired; the simulator raises it every day.
/// Why: a stale list warned every daily mod that its hook never ran.
#[test]
fn day_ready_is_wired() {
    assert!(av_mods::is_wired(Hook::DayReady));
    assert!(!av_mods::UNWIRED_HOOKS.contains(&Hook::DayReady));
}

/// Behaviour: a mod subscribed to every hook is warned about exactly the hooks the support table says never run,
/// in wire-id order, and about no other. Why: the warnings and the table are one list, in both directions.
#[test]
fn declared_only_hooks_warn_at_load() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifest = native("every", HOOK_CAPABILITIES, "");
    let linked = av_mods::Linked { locales: &[], manifest, entry: entry::<Everything> };
    let mods = load(dir.path(), vec![linked], &["every"], Timing::Play);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    let warned: Vec<Hook> = warnings_of(&mods, "every")
        .into_iter()
        .filter_map(|warning| match warning {
            ModWarning::UnwiredHook { hook, .. } => Some(hook),
            _ => None,
        })
        .collect();
    let never: Vec<Hook> = Hook::ALL.into_iter().filter(|hook| !hook_support(*hook).runs()).collect();
    assert_eq!(warned, never);
    assert_eq!(av_mods::UNWIRED_HOOKS.to_vec(), never);
    for hook in [Hook::WeekReady, Hook::Decide, Hook::PlaceLot] {
        assert!(warned.contains(&hook), "{}", hook.name());
    }
    for hook in [Hook::DayReady, Hook::Month, Hook::Tick, Hook::CityOpened, Hook::CityReady, Hook::CitySaved] {
        assert!(!warned.contains(&hook), "{}", hook.name());
    }
}

/// Behaviour: declaring a decision site the game never asks gives a launcher-visible `Unsupported` warning with
/// the table's reason; a site the game asks gives none. Why: a fix declared at a dead site silently does nothing.
#[test]
fn a_declared_only_decision_site_warns_unsupported_at_load() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = av_mods::Linked { locales: &[], manifest: native("decider", "[]", ""), entry: entry::<Decider> };
    let mods = load(dir.path(), vec![linked], &["decider"], Timing::Play);
    let Support::DeclaredOnly(why) = site_support(DecisionSite::FerryCanPass) else {
        panic!("FerryCanPass has no game call site");
    };
    let id = ModId::new("decider").expect("a valid id");
    let expected = ModWarning::Unsupported { id, op: OpId::Site(DecisionSite::FerryCanPass), why };
    assert_eq!(warnings_of(&mods, "decider"), [expected.clone()]);
    let text = expected.to_string();
    assert!(text.contains("decider") && text.contains("FerryCanPass") && text.contains(why), "{text}");
}

/// The runtime's own sources (not its tests), each cut at its first `#[cfg(test)]` module.
fn runtime_sources() -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("the source folder reads") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    // cargo test runs from the package directory, so a relative path names this crate's sources.
    walk(Path::new("src"), &mut files);
    files
        .into_iter()
        .filter(|path| !path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with("tests.rs")))
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("a source reads");
            match text.find("#[cfg(test)]\nmod ") {
                Some(at) => text[..at].to_owned(),
                None => text,
            }
        })
        .collect()
}

/// Whether the runtime has a path that calls `hook` on its subscribers: a row of the `sites!` table, or a call of
/// one of the dispatch loops (or a direct call marked with the hook) that names it.
fn dispatched(hook: Hook, sources: &[String]) -> bool {
    let variant = format!("{hook:?}");
    let token = format!("Hook::{variant}");
    const LOOPS: [&str; 7] =
        ["lifecycle(", "notice(", "notice_one(", "cancellable(", "replacement(", "collection(", "gather("];
    sources.iter().flat_map(|text| text.lines()).any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let site_row = words.len() >= 4 && words[1] == hook.name() && words[2] == variant;
        let call = line.contains(&token)
            && (LOOPS.iter().any(|call| line.contains(call)) || line.contains(&format!("Some({token})")));
        site_row || call
    })
}

/// Behaviour: every hook the support table says runs has a dispatch path in the runtime.
/// Why: classifying a hook as supported without wiring it would silence the load warning for a hook that never runs.
#[test]
fn every_hook_the_matrix_runs_has_a_runtime_dispatch() {
    let sources = runtime_sources();
    assert!(dispatched(Hook::Month, &sources) && dispatched(Hook::CityOpened, &sources), "the scan finds rows");
    let missing: Vec<&str> = Hook::ALL
        .into_iter()
        .filter(|hook| hook_support(*hook).runs() && !dispatched(*hook, &sources))
        .map(Hook::name)
        .collect();
    assert!(missing.is_empty(), "classified as running with no runtime dispatch: {missing:?}");
}
