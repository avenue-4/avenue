//! The wasm-only mods profile: native packages, and every package that needs one, are refused when the mods are
//! found, before any native code is built, opened or called; content and wasm packages load as before. The default
//! (compatibility) profile still loads native packages exactly as it did.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::native_abi::{IndexEntry, LoadError, NATIVE_ABI, current_target_triple, load};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModKind, ModPaths, ModStatus, Mods, ModsProfile,
    PROFILE_ENV, Refused, RunState, Timing, run_inline, with_profile,
};
use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar};
use zip::write::SimpleFileOptions;

struct Quiet;
impl Hooks for Quiet {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

/// Each test counts the entries of its own native mod: a call of the entry is the native loader running its code.
static REFUSED_ENTRIES: AtomicUsize = AtomicUsize::new(0);
static COMPAT_ENTRIES: AtomicUsize = AtomicUsize::new(0);
static FAMILY_ENTRIES: AtomicUsize = AtomicUsize::new(0);
static MIXED_ENTRIES: AtomicUsize = AtomicUsize::new(0);

fn quiet() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Quiet) } }
}

fn refused_entry() -> NativeMod {
    REFUSED_ENTRIES.fetch_add(1, Ordering::SeqCst);
    quiet()
}

fn compat_entry() -> NativeMod {
    COMPAT_ENTRIES.fetch_add(1, Ordering::SeqCst);
    quiet()
}

fn family_entry() -> NativeMod {
    FAMILY_ENTRIES.fetch_add(1, Ordering::SeqCst);
    quiet()
}

fn mixed_entry() -> NativeMod {
    MIXED_ENTRIES.fetch_add(1, Ordering::SeqCst);
    quiet()
}

/// A native mod `id` at 1.0.0 built for this test's build tag, its `[dependencies]` lines given as written.
fn native(id: &str, dependencies: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = []\n\
         [native]\nbuild = \"test\"\n{dependencies}"
    );
    Box::leak(text.into_boxed_str())
}

fn paths(dir: &Path) -> ModPaths {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    paths
}

/// Writes the package `id` of the mods folder with the files given.
fn package(paths: &ModPaths, id: &str, files: &[(&str, &[u8])]) {
    let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in files {
        zip.start_file(*entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// A content package `id` (files only), its `[dependencies]` lines given as written.
fn content_package(paths: &ModPaths, id: &str, dependencies: &str) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n{dependencies}"
    );
    package(paths, id, &[(MANIFEST_FILE, manifest.as_bytes())]);
}

/// A wasm package `id` with the `echo` guest.
fn wasm_package(paths: &ModPaths, id: &str) {
    let code = wat::parse_file("tests/fixtures/echo.wat").expect("valid text");
    let manifest = format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n");
    package(paths, id, &[(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())]);
}

/// Enables and trusts every mod listed (at 1.0.0).
fn enable(paths: &ModPaths, ids: &[&str]) {
    let mut choices = Choices::default();
    for id in ids {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
}

fn load_mods(paths: &ModPaths, linked: Vec<Linked>) -> Mods {
    Mods::load(LoadOptions {
        paths: Some(paths.clone()),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn status_of(mods: &Mods, id: &str) -> Option<ModStatus> {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).map(|row| row.status)
}

fn messages(mods: &Mods) -> Vec<String> {
    mods.problems().iter().map(ToString::to_string).collect()
}

/// The problem a refused package gets: it names the mod, says it is native and names the profile that refused it.
fn refusal_of<'a>(mods: &'a Mods, id: &str) -> Option<&'a ModError> {
    mods.problems().iter().find(|problem| match problem {
        ModError::Declaration { id: got, message } => {
            got.as_str() == id && message.contains("native") && message.contains("wasm-only")
        }
        _ => false,
    })
}

/// Behaviour: under `wasm-only`, an enabled, trusted native mod linked into the game and a native package of the mods
/// folder are both refused: the native entry point is never called, neither is listed nor loaded, and each gets a
/// problem naming it, saying it is native and naming the profile. Why: a WASM-only install must never build or run
/// native code, and the player must see why a mod they installed is off.
#[test]
fn a_native_package_is_refused_before_its_code_runs() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    package(&paths, "nat_pkg", &[(MANIFEST_FILE, native("nat_pkg", "").as_bytes())]);
    enable(&paths, &["nat_linked", "nat_pkg"]);
    let linked = vec![Linked { locales: &[], manifest: native("nat_linked", ""), entry: refused_entry }];
    let mods = with_profile(ModsProfile::WasmOnly, || load_mods(&paths, linked));
    assert_eq!(REFUSED_ENTRIES.load(Ordering::SeqCst), 0, "the native loader never ran the mod's entry");
    assert!(mods.load_order().is_empty(), "{:?}", mods.load_order());
    assert!(!mods.wants(Hook::Month));
    for id in ["nat_linked", "nat_pkg"] {
        assert_eq!(status_of(&mods, id), None, "{id} is not offered under wasm-only");
        assert!(refusal_of(&mods, id).is_some(), "no refusal for {id}: {:?}", messages(&mods));
    }
    let text = refusal_of(&mods, "nat_linked").expect("refused").to_string();
    assert!(text.starts_with("nat_linked:") && text.contains(PROFILE_ENV), "it says how to change it: {text}");
}

/// Behaviour: under `wasm-only`, a package that needs a native package (directly, or through another package) is
/// refused with the reason naming the native package; one whose need is optional still loads. Why: a dependent that
/// runs without the mod it was written against silently misbehaves.
#[test]
fn a_package_needing_a_native_package_is_refused_too() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    content_package(&paths, "user", "[dependencies]\nbase = \"^1\"\n");
    content_package(&paths, "deep", "[dependencies]\nuser = \"^1\"\n");
    content_package(&paths, "extra", "[dependencies.base]\nversion = \"^1\"\noptional = true\n");
    enable(&paths, &["base", "user", "deep", "extra"]);
    let linked = vec![Linked { locales: &[], manifest: native("base", ""), entry: family_entry }];
    let mods = with_profile(ModsProfile::WasmOnly, || load_mods(&paths, linked));
    assert_eq!(FAMILY_ENTRIES.load(Ordering::SeqCst), 0);
    let order: Vec<String> = mods.load_order().iter().map(|id| id.as_str().to_owned()).collect();
    assert_eq!(order, ["extra"], "only the optional dependent loads");
    for (id, dep) in [("user", "base"), ("deep", "user")] {
        assert_eq!(status_of(&mods, id), None, "{id} is not offered");
        let found = mods.problems().iter().find(|problem| {
            matches!(problem, ModError::DependencyDown { id: got, dep: down, .. }
                if got.as_str() == id && down.as_str() == dep)
        });
        let text = found.map(ToString::to_string).unwrap_or_default();
        assert!(text.contains("wasm-only"), "no profile refusal for {id} needing {dep}: {:?}", messages(&mods));
    }
}

/// Behaviour: under `wasm-only`, a content package and a wasm package load and run, next to a refused native one.
/// Why: the profile gates native code only; data packs, translations, models, audio, shaders and wasm mods stay.
#[test]
fn content_and_wasm_packages_load_under_wasm_only() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    content_package(&paths, "pack", "");
    wasm_package(&paths, "echo");
    enable(&paths, &["pack", "echo", "nat"]);
    let linked = vec![Linked { locales: &[], manifest: native("nat", ""), entry: mixed_entry }];
    let mods = with_profile(ModsProfile::WasmOnly, || load_mods(&paths, linked));
    assert_eq!(MIXED_ENTRIES.load(Ordering::SeqCst), 0);
    assert_eq!(status_of(&mods, "pack"), Some(ModStatus::Loaded(RunState::Running)), "{:?}", messages(&mods));
    assert_eq!(status_of(&mods, "echo"), Some(ModStatus::Loaded(RunState::Running)), "{:?}", messages(&mods));
    assert!(mods.wants(Hook::Month), "the wasm guest subscribes");
    assert!(refusal_of(&mods, "nat").is_some(), "{:?}", messages(&mods));
    let kinds: Vec<ModKind> = mods.rows().iter().map(|row| row.kind).collect();
    assert!(!kinds.contains(&ModKind::Native), "{kinds:?}");
}

/// Behaviour: with no profile chosen (compatibility), the same native mods load exactly as before: the linked one runs
/// its entry once and loads; the native package with no build is refused as not built, and nothing mentions a
/// profile. Why: the compatibility profile is kept for every existing install.
#[test]
fn the_compatibility_profile_still_loads_native_packages() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    package(&paths, "nat_pkg", &[(MANIFEST_FILE, native("nat_pkg", "").as_bytes())]);
    content_package(&paths, "user", "[dependencies]\nnat_linked = \"^1\"\n");
    enable(&paths, &["nat_linked", "nat_pkg", "user"]);
    let linked = vec![Linked { locales: &[], manifest: native("nat_linked", ""), entry: compat_entry }];
    let mods = with_profile(ModsProfile::Compatibility, || load_mods(&paths, linked));
    assert_eq!(COMPAT_ENTRIES.load(Ordering::SeqCst), 1, "the entry ran once");
    assert_eq!(status_of(&mods, "nat_linked"), Some(ModStatus::Loaded(RunState::Running)));
    assert_eq!(status_of(&mods, "user"), Some(ModStatus::Loaded(RunState::Running)));
    assert_eq!(status_of(&mods, "nat_pkg"), Some(ModStatus::Refused(Refused::NotBuilt)));
    assert!(mods.wants(Hook::Month));
    assert!(!messages(&mods).iter().any(|m| m.contains("wasm-only")), "{:?}", messages(&mods));
}

/// Behaviour: under `wasm-only` the native library loader refuses before it checks or opens anything (an entry whose
/// file does not exist is refused by the profile, not as a missing file); the profile is restored after the call.
/// Why: no native library may be opened in a WASM-only run, whoever calls the loader.
#[test]
fn the_native_library_loader_refuses_under_wasm_only() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let entry = IndexEntry {
        id: "ghost".to_owned(),
        version: "1.0.0".to_owned(),
        source_sha256: "ab".repeat(32),
        dylib_sha256: "cd".repeat(32),
        dylib_path: dir.path().join("libghost.bin").to_string_lossy().into_owned(),
        api_line: "1.0".to_owned(),
        native_abi: NATIVE_ABI,
        target_triple: current_target_triple().to_owned(),
    };
    // SAFETY: the file does not exist, so nothing is opened.
    let refused = with_profile(ModsProfile::WasmOnly, || unsafe { load(&entry, Timing::Play) });
    assert_eq!(refused.err(), Some(LoadError::Profile(ModsProfile::WasmOnly)));
    // SAFETY: as above.
    let compat = unsafe { load(&entry, Timing::Play) };
    assert!(matches!(compat, Err(LoadError::Entry(_))), "the default profile checks the entry: {:?}", compat.err());
}

/// Behaviour: the profile is read from its environment value: none or empty is compatibility, the two names (any case,
/// spaces around) choose theirs, anything else is an error naming the known values. Why: the launcher and players
/// choose it by that variable; a typo must be reported, not guessed.
#[test]
fn the_profile_is_chosen_by_its_environment_value() {
    use std::ffi::OsStr;
    assert_eq!(ModsProfile::from_env_value(None), Ok(ModsProfile::Compatibility));
    assert_eq!(ModsProfile::from_env_value(Some(OsStr::new(""))), Ok(ModsProfile::Compatibility));
    assert_eq!(ModsProfile::from_env_value(Some(OsStr::new(" WASM-only "))), Ok(ModsProfile::WasmOnly));
    assert_eq!(ModsProfile::from_env_value(Some(OsStr::new("compatibility"))), Ok(ModsProfile::Compatibility));
    let error = ModsProfile::from_env_value(Some(OsStr::new("wasm"))).expect_err("an unknown name");
    assert!(error.contains("wasm-only") && error.contains("compatibility") && error.contains(PROFILE_ENV), "{error}");
    assert!(ModsProfile::WasmOnly.admits(ModKind::Wasm) && ModsProfile::WasmOnly.admits(ModKind::Content));
    assert!(!ModsProfile::WasmOnly.admits(ModKind::Native));
    assert!(ModsProfile::Compatibility.admits(ModKind::Native));
}
