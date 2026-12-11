//! The compatibility stamp of a save names every mod that changes how the game behaves, not only those that declare
//! `breaks_original_saves`: a city saved while such a mod runs may not play the same without it.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, ModWarning, Mods, Timing, run_inline};
use avenue_mod_api::{API, Flow, GrowthCandidateEvent, Hook, Hooks, NativeMod, Registrar, SimHost};

struct Watcher;

impl Hooks for Watcher {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

struct Picky;

impl Hooks for Picky {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::GrowthCandidate);
    }
    fn growth_candidate(&self, _host: &mut dyn SimHost, _e: &mut GrowthCandidateEvent) -> Flow {
        Flow::Continue
    }
}

fn watcher() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Watcher) } }
}

fn picky() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Picky) } }
}

const WATCHER: &str = "id = \"watcher\"\nname = \"watcher\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";
const PICKY: &str = "id = \"picky\"\nname = \"picky\"\nversion = \"2.1.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"sim-write\"]\n[native]\nbuild = \"test\"\n";
const POLICY: &str = "id = \"policy\"\nname = \"policy\"\nversion = \"3.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"networks\"]\n[native]\nbuild = \"test\"\n[network_policy]\ndiagonal_streets = true\n";

fn start(dir: &Path, linked: Vec<Linked>, enabled: &[(&str, &str)]) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), true);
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

fn stamped(mods: &Mods) -> Vec<(String, String, String)> {
    Mods::compat_stamp_in(&mods.city_saving())
}

/// Behaviour: a mod that only observes leaves no stamp, so a vanilla save gets no byte added.
/// Why: the stamp is for mods that change what the game does.
#[test]
fn an_observing_mod_is_not_stamped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: WATCHER, entry: watcher }];
    let mods = start(dir.path(), linked, &[("watcher", "1.0.0")]);
    // The mod runs (an empty stamp of a mod that never loaded would prove nothing).
    let statuses: Vec<_> = mods.rows().into_iter().map(|row| row.status).collect();
    assert_eq!(statuses, [av_mods::ModStatus::Loaded(av_mods::RunState::Running)]);
    assert!(stamped(&mods).is_empty());
}

/// Behaviour: a mod subscribed to a behaviour-changing hook is stamped with the hooks it answers, without having
/// to declare `breaks_original_saves`.
#[test]
fn a_mod_that_answers_a_behaviour_hook_is_stamped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: PICKY, entry: picky }];
    let mods = start(dir.path(), linked, &[("picky", "2.1.0")]);
    let stamp = stamped(&mods);
    assert_eq!(stamp.len(), 1, "{stamp:?}");
    assert_eq!(stamp[0].0, "picky");
    assert_eq!(stamp[0].1, "2.1.0");
    assert!(stamp[0].2.contains("GrowthCandidate"), "{stamp:?}");
}

/// Behaviour: a `[network_policy]` leaves no stamp and the mod is warned that the table does nothing yet.
/// Why: no part of the game reads the table, so the city plays exactly as without the mod; stamping it would refuse
/// a save for a change that never happened.
#[test]
fn unwired_policy_does_not_stamp() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: POLICY, entry: watcher }];
    let mods = start(dir.path(), linked, &[("policy", "3.0.0")]);
    let statuses: Vec<_> = mods.rows().into_iter().map(|row| row.status).collect();
    assert_eq!(statuses, [av_mods::ModStatus::Loaded(av_mods::RunState::Running)]);
    assert!(stamped(&mods).is_empty(), "{:?}", stamped(&mods));
    let id = ModId::new("policy").expect("a valid id");
    assert_eq!(mods.warnings(), [ModWarning::NotWired { id, table: "network_policy" }]);
    assert!(mods.warnings()[0].to_string().contains("[network_policy]"));
}

/// Behaviour: `[resources] patches` leaves no stamp either, and is warned the same way.
/// Why: the game applies no exemplar patch of a mod yet, so nothing in the city changes.
#[test]
fn unwired_resource_patches_do_not_stamp() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let manifest = POLICY
        .replace("\"networks\"", "\"resources\"")
        .replace("[network_policy]\ndiagonal_streets = true\n", "[resources]\npatches = true\n");
    let linked = vec![Linked { locales: &[], manifest: manifest.leak(), entry: watcher }];
    let mods = start(dir.path(), linked, &[("policy", "3.0.0")]);
    assert!(stamped(&mods).is_empty(), "{:?}", stamped(&mods));
    let id = ModId::new("policy").expect("a valid id");
    assert_eq!(mods.warnings(), [ModWarning::NotWired { id, table: "resources" }]);
}

/// A mod that breaks the original's saves, which the game declares size-bound.
const SIZED: &str = "id = \"sized\"\nname = \"sized\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n[compatibility]\nbreaks_original_saves = true\nreason = \"A city larger than 256 cells\"\n";

/// The `SIZED` mod running, declared size-bound as the game declares a size-bound mod.
fn sized(dir: &Path) -> Mods {
    let linked = vec![Linked { locales: &[], manifest: SIZED, entry: watcher }];
    let mut mods = start(dir, linked, &[("sized", "0.1.0")]);
    assert!(mods.is_running("sized"), "{:?}", mods.problems());
    mods.stamp_when_city_exceeds_original_size("sized");
    mods
}

/// Behaviour: a size-bound save-breaking mod leaves the saves of original-size cities (up to 256 cells a side)
/// without any stamp, and stamps every city larger than that on either axis.
/// Why: the original game opens any city of its own sizes; only the larger ones use a layout it cannot load.
#[test]
fn a_size_bound_mod_stamps_only_cities_beyond_the_original_size() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = sized(dir.path());
    assert!(mods.stamps_only_beyond_original_size("sized"), "the declaration is kept");
    assert!(!mods.stamps_only_beyond_original_size("other"), "only for the mod declared");
    for cells in [(64, 64), (128, 128), (256, 256)] {
        let records = mods.city_saving_sized(cells);
        assert!(records.iter().all(|r| r.key != av_mods::compat_stamp_key()), "{cells:?} carries a stamp");
    }
    for cells in [(640, 384), (384, 640), (257, 64), (512, 512)] {
        let stamp = Mods::compat_stamp_in(&mods.city_saving_sized(cells));
        assert_eq!(stamp.len(), 1, "{cells:?}: {stamp:?}");
        assert_eq!(stamp[0].0, "sized", "{cells:?}");
    }
}

/// Behaviour: without the declaration the same mod stamps every save, whatever the size, and so does a save whose
/// size is not known. Why: `breaks_original_saves` alone means every city the mod touched may not open.
#[test]
fn an_undeclared_save_breaking_mod_stamps_every_size() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: SIZED, entry: watcher }];
    let mods = start(dir.path(), linked, &[("sized", "0.1.0")]);
    assert_eq!(Mods::compat_stamp_in(&mods.city_saving_sized((128, 128))).len(), 1);
    drop(mods);
    let declared = tempfile::tempdir().expect("a temp folder");
    assert_eq!(stamped(&sized(declared.path())).len(), 1, "an unknown size keeps the stamp");
}

/// Behaviour: an original-size city whose save already names a size-bound mod is saved without that entry, while
/// another mod's entry stays. Why: its layout is the original's, so the entry only kept it from opening there.
#[test]
fn an_original_size_city_drops_a_carried_size_bound_entry() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = sized(dir.path());
    let entries = [
        av_mods::CompatEntry { mod_id: "absent".into(), version: "1.0.0".into(), reason: "kept".into() },
        av_mods::CompatEntry { mod_id: "sized".into(), version: "0.1.0".into(), reason: "old".into() },
    ];
    let record =
        av_mods::SavedRecord { key: av_mods::compat_stamp_key(), bytes: av_mods::encode_compat_stamp(&entries) };
    mods.city_opened(vec![record]);
    let stamp = Mods::compat_stamp_in(&mods.city_saving_sized((128, 128)));
    assert_eq!(stamp.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["absent"]);
    let giant = Mods::compat_stamp_in(&mods.city_saving_sized((640, 384)));
    assert_eq!(giant.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["absent", "sized"]);
}

/// Behaviour: a city saved while a behaviour-hook mod runs carries a stamp naming that mod with its version and the
/// hooks it answered (no `breaks_original_saves` needed); opened in a session where the mod is off, the stamp is read
/// back and names a mod that is not running (what makes the game refuse the open), a save made there keeps the entry,
/// and a session with the mod on finds it running again.
/// Why: the refusal rests on the stamp that real saves carry, and a hand-built stamp would not prove that a mod that
/// only answers a hook leaves one. The text of the refusal itself is built in the game's `mod_save` module.
#[test]
fn a_city_saved_with_a_behaviour_hook_mod_names_it_when_the_mod_is_off() {
    let first = tempfile::tempdir().expect("a temp folder");
    let running =
        start(first.path(), vec![Linked { locales: &[], manifest: PICKY, entry: picky }], &[("picky", "2.1.0")]);
    assert!(running.is_running("picky"), "{:?}", running.problems());
    let saved = running.city_saving();
    assert!(saved.iter().any(|r| r.key == av_mods::compat_stamp_key()), "the save carries the stamp");

    // The same game started with the mod installed but off.
    let second = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: PICKY, entry: picky }];
    let mut without = start(second.path(), linked, &[]);
    assert!(!without.is_running("picky"));
    let entries = Mods::compat_stamp_in(&saved);
    assert_eq!(entries.len(), 1, "{entries:?}");
    let (id, version, reason) = &entries[0];
    assert_eq!((id.as_str(), version.as_str()), ("picky", "2.1.0"));
    assert!(reason.contains("GrowthCandidate"), "{reason}");
    let missing: Vec<&str> = entries.iter().filter(|e| !without.is_running(&e.0)).map(|e| e.0.as_str()).collect();
    assert_eq!(missing, ["picky"], "the stamped mod is not running, so the open is refused");

    // A city opened that way and saved again keeps naming the mod.
    without.city_opened(saved.clone());
    let again = Mods::compat_stamp_in(&without.city_saving());
    assert_eq!(again.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["picky"]);

    // With the mod on, nothing is missing.
    let third = tempfile::tempdir().expect("a temp folder");
    let with = start(third.path(), vec![Linked { locales: &[], manifest: PICKY, entry: picky }], &[("picky", "2.1.0")]);
    assert!(entries.iter().all(|e| with.is_running(&e.0)));
}
