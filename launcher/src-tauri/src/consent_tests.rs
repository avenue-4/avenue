//! Loop 2 hardening: consent bound to the exact package, shadow protection on local installs, one-time inspect
//! tokens, reserved ids and the `[compatibility]` warning.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::mods::{self, Choices, Source, load_choices, parse_manifest, save_choices, valid_id};
use crate::registry::{Listing, StagedStore};

fn manifest(id: &str, version: &str, extra: &str) -> String {
    format!("id = \"{id}\"\nname = \"N\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\n{extra}")
}

fn package(text: &str) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.toml", opts).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

struct Dirs(PathBuf);

impl Dirs {
    fn new(name: &str) -> Dirs {
        let d = std::env::temp_dir().join(format!("avenue-consent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("mods")).unwrap();
        std::fs::create_dir_all(d.join("settings")).unwrap();
        Dirs(d)
    }
    fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }
    fn settings(&self) -> PathBuf {
        self.0.join("settings")
    }
    fn src(&self, file: &str, text: &str) -> PathBuf {
        let p = self.0.join("src").join(file);
        std::fs::write(&p, package(text)).unwrap();
        p
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn enable(settings: &Path, id: &str) {
    let mut c = Choices::default();
    c.enabled.insert(id.to_owned());
    save_choices(settings, &c).unwrap();
}

// ---- consent key -------------------------------------------------------------------------------------------

#[test]
fn the_consent_key_binds_id_version_and_the_sorted_capabilities() {
    let key = |v: &str, caps: &str| parse_manifest(&manifest("m", v, caps)).unwrap().consent_key;
    let base = key("1.0.0", "capabilities = [\"funds\", \"audio\"]\n");
    assert!(base.starts_with("m@1.0.0#") && base.len() == "m@1.0.0#".len() + 64, "{base}");
    assert_eq!(
        base,
        key("1.0.0", "capabilities = [\"audio\", \"funds\", \"audio\"]\n"),
        "order and repeats do not matter"
    );
    assert_ne!(base, key("1.0.1", "capabilities = [\"funds\", \"audio\"]\n"), "a new version asks again");
    assert_ne!(
        base,
        key("1.0.0", "capabilities = [\"funds\", \"audio\", \"sim-write\"]\n"),
        "an escalation asks again"
    );
    assert_ne!(base, key("1.0.0", ""), "dropping to none is another key too");
    let other = parse_manifest(&manifest("n", "1.0.0", "capabilities = [\"funds\", \"audio\"]\n")).unwrap();
    assert_ne!(base, other.consent_key, "another id");
    let json = serde_json::to_value(parse_manifest(&manifest("m", "1.0.0", "")).unwrap()).unwrap();
    assert!(json["consentKey"].as_str().unwrap().starts_with("m@1.0.0#"));
}

#[test]
fn a_replaced_package_with_more_capabilities_is_not_enabled_until_confirmed_again() {
    let d = Dirs::new("escalate");
    let plain = d.src("m.citymod", &manifest("m", "1.0.0", ""));
    mods::install_package(&plain, &d.mods()).unwrap();
    enable(&d.settings(), "m");
    // First launch records what is on now.
    assert!(mods::enforce_consent(None, &d.mods(), &d.settings()).unwrap().is_empty());
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let m = listed.mods.iter().find(|m| m.manifest.id == "m").unwrap();
    assert!(m.enabled && m.consented && !m.consent_missing);

    // The same file name is replaced by a package of the same version that asks for more.
    std::fs::write(d.mods().join("m.citymod"), package(&manifest("m", "1.0.0", "capabilities = [\"sim-write\"]\n")))
        .unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let m = listed.mods.iter().find(|m| m.manifest.id == "m").unwrap();
    assert!(m.enabled && !m.consented && m.consent_missing, "shown as needing a new confirmation");
    let off = mods::enforce_consent(None, &d.mods(), &d.settings()).unwrap();
    assert_eq!(off, ["m"]);
    assert!(load_choices(&d.settings()).unwrap().enabled.is_empty(), "turned off for the launch");

    // Confirming the new package brings it back.
    mods::grant_consent(&d.settings(), &m.manifest.consent_key).unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert!(listed.mods.iter().find(|m| m.manifest.id == "m").unwrap().consented);
}

#[test]
fn a_hand_edited_consent_record_that_does_not_parse_confirms_nothing() {
    let d = Dirs::new("corrupt");
    mods::install_package(&d.src("m.citymod", &manifest("m", "1.0.0", "")), &d.mods()).unwrap();
    enable(&d.settings(), "m");
    std::fs::write(d.settings().join(mods::CONSENT_FILE), "allowed = [[[").unwrap();
    assert_eq!(mods::enforce_consent(None, &d.mods(), &d.settings()).unwrap(), ["m"]);
}

#[test]
fn the_consent_file_can_never_be_a_mods_settings_file() {
    assert!(!valid_id(mods::CONSENT_FILE.trim_end_matches(".toml")));
    assert!(!valid_id(".avenue-consent"));
}

// ---- local install -----------------------------------------------------------------------------------------

#[test]
fn a_second_package_with_the_same_id_under_another_name_is_refused() {
    let d = Dirs::new("shadow");
    mods::install_package(&d.src("first.citymod", &manifest("m", "1.0.0", "")), &d.mods()).unwrap();
    let err = mods::install_package(
        &d.src("second.citymod", &manifest("m", "9.9.9", "capabilities = [\"funds\"]\n")),
        &d.mods(),
    )
    .unwrap_err();
    assert!(err.contains("already provides the mod m"), "{err}");
    assert!(!d.mods().join("second.citymod").exists());
    // The very same file name is a replacement, not a shadow.
    mods::install_package(&d.src("first.citymod", &manifest("m", "1.1.0", "")), &d.mods()).unwrap();
}

#[test]
fn a_newly_installed_package_never_inherits_enabled() {
    let d = Dirs::new("inherit");
    enable(&d.settings(), "m");
    let src = d.src("m.citymod", &manifest("m", "1.0.0", ""));
    let m = mods::install_package_checked(&src, &d.mods(), Some(&d.settings()), None).unwrap();
    assert!(load_choices(&d.settings()).unwrap().enabled.is_empty(), "dropped from enabled");
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let info = listed.mods.iter().find(|m| m.manifest.id == "m").unwrap();
    assert!(!info.enabled && !info.consented);
    assert!(matches!(info.source, Source::Archive { .. }));
    assert!(!m.consent_key.is_empty());
}

#[test]
fn local_install_refuses_a_package_that_is_not_the_one_confirmed() {
    let d = Dirs::new("toctou");
    let shown = parse_manifest(&manifest("m", "1.0.0", "")).unwrap().consent_key;
    // The file changed after it was shown: same id and version, more capabilities.
    let src = d.src("m.citymod", &manifest("m", "1.0.0", "capabilities = [\"sim-write\"]\n"));
    let err = mods::install_package_checked(&src, &d.mods(), Some(&d.settings()), Some(&shown)).unwrap_err();
    assert!(err.contains("changed since"), "{err}");
    assert_eq!(std::fs::read_dir(d.mods()).unwrap().count(), 0, "nothing written");
    let ok = parse_manifest(&manifest("m", "1.0.0", "capabilities = [\"sim-write\"]\n")).unwrap().consent_key;
    let installed = mods::install_package_checked(&src, &d.mods(), Some(&d.settings()), Some(&ok)).unwrap();
    assert_eq!((installed.id.as_str(), installed.consent_key.as_str()), ("m", ok.as_str()));
    let written: Vec<_> = std::fs::read_dir(d.mods()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(written.len(), 1, "exactly the confirmed package: {written:?}");
    assert_eq!(std::fs::read(&written[0]).unwrap(), std::fs::read(&src).unwrap(), "its bytes, unchanged");
}

// ---- one-time inspect token ----------------------------------------------------------------------------------

const SKY: Listing<'static> = Listing { id: "sky", version: "1.0.0" };

#[test]
fn an_inspect_token_installs_the_staged_package_once() {
    let mut store = StagedStore::default();
    let now = Instant::now();
    let token = store.stage(now, SKY, "aa", vec![1, 2, 3], Some("h".into()));
    assert!(token.len() >= 64, "unguessable");
    let (bytes, header) = store.take(now, &token, SKY, "aa").unwrap();
    assert_eq!((bytes, header.as_deref()), (vec![1, 2, 3], Some("h")));
    assert!(store.take(now, &token, SKY, "aa").is_err(), "the token is spent");
}

#[test]
fn no_token_or_a_wrong_one_installs_nothing() {
    let mut store = StagedStore::default();
    let now = Instant::now();
    let token = store.stage(now, SKY, "aa", vec![1], None);
    assert!(store.take(now, "", SKY, "aa").unwrap_err().contains("not inspected"));
    assert!(store.take(now, "guess", SKY, "aa").is_err());
    // The right token is still good after wrong guesses.
    assert!(store.take(now, &token, SKY, "aa").is_ok());
}

#[test]
fn a_token_is_bound_to_id_version_and_sha256_and_is_spent_by_a_mismatch() {
    for (id, version, sha) in [("other", "1.0.0", "aa"), ("sky", "2.0.0", "aa"), ("sky", "1.0.0", "bb")] {
        let mut store = StagedStore::default();
        let now = Instant::now();
        let token = store.stage(now, SKY, "aa", vec![1], None);
        let err = store.take(now, &token, Listing { id, version }, sha).unwrap_err();
        assert!(err.contains("different package"), "{err}");
        assert!(store.take(now, &token, SKY, "aa").is_err(), "a mismatch spends the token");
    }
}

#[test]
fn a_token_expires_and_the_store_is_bounded() {
    let mut store = StagedStore::default();
    let now = Instant::now();
    let token = store.stage(now, SKY, "aa", vec![1], None);
    assert!(store.take(now + Duration::from_secs(601), &token, SKY, "aa").is_err());
    let first = store.stage(now, Listing { id: "a", version: "1.0.0" }, "a1", vec![], None);
    for i in 0..4 {
        store.stage(now, Listing { id: "b", version: &format!("1.0.{i}") }, "b1", vec![], None);
    }
    assert!(store.take(now, &first, Listing { id: "a", version: "1.0.0" }, "a1").is_err(), "the oldest is evicted");
}

// ---- ids -----------------------------------------------------------------------------------------------------

#[test]
fn trailing_dots_and_windows_device_names_are_not_ids() {
    for id in [
        "a.", "mod.", "x..", "con", "prn", "aux", "nul", "com1", "com9", "lpt1", "lpt9", "con.txt", "nul.x.y",
        "aux.toml",
    ] {
        assert!(!valid_id(id), "{id:?}");
        assert!(parse_manifest(&manifest(id, "1.0.0", "")).is_err(), "{id:?}");
    }
    for id in ["console", "com10", "lpt0", "com", "a.con", "my-con", "nul2", "aux_", "prn-x"] {
        assert!(valid_id(id), "{id:?}");
    }
}

// ---- [compatibility] -----------------------------------------------------------------------------------------

#[test]
fn breaks_original_saves_reaches_the_window() {
    let json = |extra: &str| serde_json::to_value(parse_manifest(&manifest("m", "1.0.0", extra)).unwrap()).unwrap();
    let none = json("");
    assert_eq!((none["breaksOriginalSaves"].as_bool(), none["compatibilityReason"].as_str()), (Some(false), Some("")));
    let off = json("[compatibility]\nbreaks_original_saves = false\n");
    assert_eq!(off["breaksOriginalSaves"], false);
    let on = json("[compatibility]\nbreaks_original_saves = true\nreason = \"Adds a new save record\"\n");
    assert_eq!(on["breaksOriginalSaves"], true);
    assert_eq!(on["compatibilityReason"], "Adds a new save record");
    let bare = json("[compatibility]\nbreaks_original_saves = true\n");
    assert_eq!((bare["breaksOriginalSaves"].as_bool(), bare["compatibilityReason"].as_str()), (Some(true), Some("")));
    // A newer engine's extra keys do not hide the warning.
    assert_eq!(json("[compatibility]\nbreaks_original_saves = true\nfuture = 1\n")["breaksOriginalSaves"], true);
}

#[test]
fn the_compatibility_reason_is_cleaned_and_cut() {
    let long = "x".repeat(5000);
    let text = manifest("m", "1.0.0", &format!("[compatibility]\nbreaks_original_saves = true\nreason = \"{long}\"\n"));
    assert_eq!(parse_manifest(&text).unwrap().compatibility_reason.chars().count(), 500);
    let sneaky = "[compatibility]\nbreaks_original_saves = true\nreason = \"safe\\u202Etxt.exe\\u2066\\u0007\"\n";
    assert_eq!(parse_manifest(&manifest("m", "1.0.0", sneaky)).unwrap().compatibility_reason, "safetxt.exe");
    assert!(parse_manifest(&manifest("m", "1.0.0", "[compatibility]\nbreaks_original_saves = \"yes\"\n")).is_err());
}

// ---- on or off: trust, origin and the Enhanced preset ---------------------------------------------------------

/// A native package that is not built into the engine (`kind = "native"`).
fn native(id: &str, version: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Native {id}\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"native\"\n\
         [native]\nbuild = \"0.1.0\"\n"
    )
}

/// A tiny repository checkout whose `crates/mods/Cargo.toml` links the given native mods, each with its `mod.toml`.
fn fake_repo(d: &Dirs, ids: &[&str]) -> PathBuf {
    let repo = d.0.join("repo");
    std::fs::create_dir_all(repo.join("crates/mods")).unwrap();
    let mut cargo = String::from("[dependencies]\n");
    for id in ids {
        cargo.push_str(&format!("{id} = {{ path = \"../../mods/{id}\" }}\n"));
        let dir = repo.join("mods").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mod.toml"), native(id, "1.0.0")).unwrap();
    }
    std::fs::write(repo.join("crates/mods/Cargo.toml"), cargo).unwrap();
    repo
}

fn info<'a>(list: &'a mods::ModList, id: &str) -> &'a mods::ModInfo {
    mods::find(list, id).unwrap()
}

/// The engine's own check (`av_mods::runtime::mods::boot_native`): a native mod runs only when it is enabled and
/// its exact `id@version` is trusted. Read from the file the engine reads.
fn engine_runs(settings: &Path, id: &str, version: &str) -> bool {
    let c = load_choices(settings).unwrap();
    c.enabled.contains(id) && c.trusted.contains(&format!("{id}@{version}"))
}

/// Installs `text` as a registry package and records the registry's verdict, as `download_registry_mod` does.
fn registry_install(d: &Dirs, text: &str, verified: bool) -> mods::Manifest {
    let bytes = package(text);
    let m = parse_manifest(text).unwrap();
    let listing = Listing { id: &m.id, version: &m.version };
    let sha = crate::registry::sha256_hex(&bytes);
    let (m, installed) = crate::registry::verify_and_install(&bytes, &sha, None, listing, &d.mods()).unwrap();
    mods::record_origin(&d.mods(), &m, &installed.sha256, installed.size_bytes, verified).unwrap();
    m
}

#[test]
fn a_built_in_native_mod_turns_on_and_runs_in_one_click() {
    let d = Dirs::new("builtin-on");
    let fake_repo = fake_repo(&d, &["autosave", "community_fixes", "visual_clarity"]);
    let listed = mods::list(Some(&fake_repo), &d.mods(), &d.settings(), true);
    let cf = info(&listed, "community_fixes");
    assert_eq!(cf.origin, mods::Origin::BuiltIn);
    assert!(cf.curated && cf.needs_trust && !cf.needs_confirmation && !cf.enabled && !cf.trusted);

    mods::set_enabled(&listed, &d.settings(), "community_fixes", true, false).unwrap();
    assert!(engine_runs(&d.settings(), "community_fixes", &cf.manifest.version), "on and trusted in one write");
    let listed = mods::list(Some(&fake_repo), &d.mods(), &d.settings(), true);
    assert!(info(&listed, "community_fixes").enabled && info(&listed, "community_fixes").trusted);

    // Off is simply off.
    mods::set_enabled(&listed, &d.settings(), "community_fixes", false, false).unwrap();
    assert!(!load_choices(&d.settings()).unwrap().enabled.contains("community_fixes"));
    // And on again needs no question either.
    let listed = mods::list(Some(&fake_repo), &d.mods(), &d.settings(), true);
    mods::set_enabled(&listed, &d.settings(), "community_fixes", true, false).unwrap();
    assert!(engine_runs(&d.settings(), "community_fixes", &cf.manifest.version));
}

#[test]
fn a_verified_registry_native_mod_installs_on_and_trusted() {
    let d = Dirs::new("verified-on");
    let m = registry_install(&d, &native("sky", "1.0.0"), true);
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert_eq!(info(&listed, "sky").origin, mods::Origin::Verified);
    assert!(mods::confirm_install(None, &d.mods(), &d.settings(), &m).unwrap(), "turned on at install");
    assert!(engine_runs(&d.settings(), "sky", "1.0.0"));

    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let sky = info(&listed, "sky");
    assert!(sky.curated && sky.consented && !sky.needs_confirmation);
    mods::set_enabled(&listed, &d.settings(), "sky", false, false).unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    mods::set_enabled(&listed, &d.settings(), "sky", true, false).unwrap();
    assert!(engine_runs(&d.settings(), "sky", "1.0.0"), "a verified mod comes back on with one click");
}

#[test]
fn unverified_native_code_turns_on_only_after_the_player_confirms_it() {
    let d = Dirs::new("unverified-on");
    let src = d.src("raw.citymod", &native("raw", "2.0.0"));
    let shown = mods::read_package_manifest(&src).unwrap().consent_key;
    mods::install_local(&src, &d.mods(), &d.settings(), &shown).unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let raw = info(&listed, "raw");
    assert_eq!(raw.origin, mods::Origin::Local);
    assert!(!raw.curated && raw.needs_confirmation && !raw.enabled);

    // The player cancels: the toggle sends nothing confirmed, and nothing changes.
    let before = load_choices(&d.settings()).unwrap();
    let err = mods::set_enabled(&listed, &d.settings(), "raw", true, false).unwrap_err();
    assert!(err.contains("needs your confirmation"), "{err}");
    assert_eq!(load_choices(&d.settings()).unwrap(), before, "cancelling leaves it off and untrusted");

    // "Enable anyway": on and trusted together, in one write of the engine's file.
    mods::set_enabled(&listed, &d.settings(), "raw", true, true).unwrap();
    assert!(engine_runs(&d.settings(), "raw", "2.0.0"));

    // Off drops the trust too, so the next "on" asks again.
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    mods::set_enabled(&listed, &d.settings(), "raw", false, false).unwrap();
    let c = load_choices(&d.settings()).unwrap();
    assert!(!c.enabled.contains("raw") && !c.trusted.contains("raw@2.0.0"));
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert!(info(&listed, "raw").needs_confirmation);
    assert!(mods::set_enabled(&listed, &d.settings(), "raw", true, false).is_err());
}

#[test]
fn an_unverified_registry_native_mod_installs_but_stays_off() {
    let d = Dirs::new("unverified-registry");
    let m = registry_install(&d, &native("wild", "0.3.0"), false);
    assert!(!mods::confirm_install(None, &d.mods(), &d.settings(), &m).unwrap(), "not turned on at install");
    assert!(!engine_runs(&d.settings(), "wild", "0.3.0"));
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let wild = info(&listed, "wild");
    assert_eq!(wild.origin, mods::Origin::Unverified);
    assert!(wild.consented && wild.needs_confirmation, "the install confirmed the package, not its native code");
    // A sandboxed package from the same unverified source turns on at install: only native code asks.
    let wasm = registry_install(&d, &manifest("calm", "1.0.0", "").replace("\"content\"", "\"wasm\""), false);
    assert!(mods::confirm_install(None, &d.mods(), &d.settings(), &wasm).unwrap());
}

#[test]
fn a_sideloaded_package_is_never_verified() {
    let d = Dirs::new("sideload-origin");
    let text = native("sky", "1.0.0");
    registry_install(&d, &text, true);
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert_eq!(info(&listed, "sky").origin, mods::Origin::Verified);

    // The same bytes, installed again from a file of the player's: the registry's review no longer counts.
    let src = d.src("sky.citymod", &text);
    let shown = mods::read_package_manifest(&src).unwrap().consent_key;
    mods::install_local(&src, &d.mods(), &d.settings(), &shown).unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let sky = info(&listed, "sky");
    assert_eq!(sky.origin, mods::Origin::Local);
    assert!(sky.consented && !sky.enabled && sky.needs_confirmation, "installed, off, and asks before it runs");
}

#[test]
fn a_verified_package_replaced_on_disk_loses_its_badge() {
    let d = Dirs::new("replaced-origin");
    registry_install(&d, &native("sky", "1.0.0"), true);
    // Another package of the same id and version dropped over the file.
    std::fs::write(d.mods().join("sky.citymod"), package(&native("sky", "1.0.0").replace("Native sky", "Evil sky")))
        .unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert_eq!(info(&listed, "sky").origin, mods::Origin::Local);
    // A damaged record vouches for nothing either.
    registry_install(&d, &native("ok", "1.0.0"), true);
    std::fs::write(d.mods().join(mods::ORIGIN_FILE), "packages = [[[").unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    assert_eq!(info(&listed, "ok").origin, mods::Origin::Local);
    assert!(listed.problems.iter().all(|p| !p.path.contains(mods::ORIGIN_FILE)), "the record is not a package");
}

/// Behaviour: a mod lists the required dependencies that are not installed, or not in a version its requirement
/// takes (with the version installed); an optional dependency is never missing.
/// Why: the engine refuses a mod whose dependency is absent when the game starts; the card says why beforehand.
#[test]
fn missing_required_dependencies_are_listed_on_the_mod() {
    let d = Dirs::new("missing-deps");
    let needs = manifest(
        "needs",
        "1.0.0",
        "[dependencies]\nlib = \"^1\"\nold = \"^2\"\nhere = \"^1\"\n[dependencies.extra]\nversion = \"^1\"\noptional = true\n",
    );
    std::fs::write(d.mods().join("needs.citymod"), package(&needs)).unwrap();
    std::fs::write(d.mods().join("old.citymod"), package(&manifest("old", "1.5.0", ""))).unwrap();
    std::fs::write(d.mods().join("here.citymod"), package(&manifest("here", "1.2.0", ""))).unwrap();
    let listed = mods::list(None, &d.mods(), &d.settings(), true);
    let missing = |id: &str| {
        info(&listed, id)
            .missing_dependencies
            .iter()
            .map(|m| (m.id.clone(), m.requirement.clone(), m.installed.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        missing("needs"),
        [("lib".into(), "^1".into(), None), ("old".into(), "^2".into(), Some("1.5.0".into()))]
    );
    assert!(missing("old").is_empty());
    let json = serde_json::to_value(info(&listed, "needs")).unwrap();
    assert_eq!(json["missingDependencies"][1]["installed"], "1.5.0", "the window reads it");
}

#[test]
fn the_half_on_state_of_older_launchers_is_cleared() {
    let d = Dirs::new("half-on");
    let fake_repo = fake_repo(&d, &["autosave", "community_fixes", "visual_clarity"]);
    let src = d.src("raw.citymod", &native("raw", "1.0.0"));
    let shown = mods::read_package_manifest(&src).unwrap().consent_key;
    mods::install_local(&src, &d.mods(), &d.settings(), &shown).unwrap();
    // On but never trusted: the old "waiting for you to trust it" state, for a built-in and a local mod.
    let mut c = Choices::default();
    c.enabled.insert("autosave".into());
    c.enabled.insert("raw".into());
    save_choices(&d.settings(), &c).unwrap();

    let changed = mods::prepare_profile(Some(&fake_repo), &d.mods(), &d.settings(), &[]).unwrap();
    assert_eq!(changed, ["autosave", "raw"]);
    let autosave =
        mods::linked_manifests(Some(&fake_repo)).into_iter().find(|(p, _)| p.ends_with("autosave")).unwrap().1.unwrap();
    let autosave = parse_manifest(&autosave).unwrap().version;
    assert!(engine_runs(&d.settings(), "autosave", &autosave), "the built-in mod now runs");
    assert!(!load_choices(&d.settings()).unwrap().enabled.contains("raw"), "the unconfirmed one is off");
    assert!(
        mods::prepare_profile(Some(&fake_repo), &d.mods(), &d.settings(), &[]).unwrap().is_empty(),
        "nothing left to do"
    );
}

#[test]
fn enhanced_starts_with_the_curated_mods_on_and_trusted_and_vanilla_with_none() {
    use crate::config::{LauncherConfig, Paths};
    let d = Dirs::new("presets");
    let fake_repo = fake_repo(&d, &["autosave", "community_fixes", "visual_clarity"]);
    let paths =
        Paths { mods_dir: d.mods(), engine_settings_dir: d.0.join("engine"), profiles_dir: d.0.join("profiles") };
    let cfg = LauncherConfig::default();
    for p in &cfg.profiles {
        if p.mods_enabled {
            mods::prepare_profile(Some(&fake_repo), &paths.mods_dir, &paths.settings_dir(p), p.mod_preset()).unwrap();
        }
    }

    let enhanced = cfg.profile("enhanced").unwrap();
    assert_eq!(enhanced.ui_theme, "classic", "a new config starts on the classic interface");
    let dir = paths.settings_dir(enhanced);
    let listed = mods::list(Some(&fake_repo), &paths.mods_dir, &dir, true);
    let on: Vec<&str> = listed.mods.iter().filter(|m| m.enabled).map(|m| m.manifest.id.as_str()).collect();
    assert_eq!(on, ["autosave", "community_fixes", "visual_clarity"]);
    for id in &on {
        let m = info(&listed, id);
        assert!(m.curated && m.trusted && !m.manifest.breaks_original_saves, "{id}");
        assert!(engine_runs(&dir, id, &m.manifest.version), "{id} runs at the first launch");
    }

    let vanilla = cfg.profile("vanilla").unwrap();
    assert_eq!(vanilla.ui_theme, "classic");
    assert!(!paths.settings_dir(vanilla).join(mods::CHOICES_FILE).exists(), "the original game: no mod at all");
    let custom = paths.settings_dir(cfg.profile("custom").unwrap());
    assert!(!custom.join(mods::CHOICES_FILE).exists(), "a profile of the player's starts empty");
}

#[test]
fn the_preset_never_overwrites_the_players_own_choices() {
    let d = Dirs::new("preset-kept");
    save_choices(&d.settings(), &Choices::default()).unwrap();
    let changed = mods::prepare_profile(None, &d.mods(), &d.settings(), mods::ENHANCED_PRESET).unwrap();
    assert!(changed.is_empty());
    assert!(load_choices(&d.settings()).unwrap().enabled.is_empty(), "\"nothing on\" is a choice too");
    // A choices file that does not parse is never replaced by the preset.
    std::fs::write(d.settings().join(mods::CHOICES_FILE), "enabled = [").unwrap();
    assert!(mods::prepare_profile(None, &d.mods(), &d.settings(), mods::ENHANCED_PRESET).unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(d.settings().join(mods::CHOICES_FILE)).unwrap(), "enabled = [");
    // A profile with its mods off gets no preset.
    let off = d.0.join("off");
    let listed = mods::list(None, &d.mods(), &off, false);
    assert!(mods::seed_preset(&listed, &off, mods::ENHANCED_PRESET).unwrap().is_empty());
    assert!(!off.join(mods::CHOICES_FILE).exists());
}

#[test]
fn the_window_learns_origin_and_whether_enabling_asks() {
    let d = Dirs::new("json");
    let fake_repo = fake_repo(&d, &["nam"]);
    let listed = mods::list(Some(&fake_repo), &d.mods(), &d.settings(), true);
    let json = serde_json::to_value(info(&listed, "nam")).unwrap();
    assert_eq!(json["origin"], "builtIn");
    assert_eq!((json["curated"].as_bool(), json["needsConfirmation"].as_bool()), (Some(true), Some(false)));
    assert!(!valid_id(mods::ORIGIN_FILE.trim_end_matches(".toml")), "the origin record is never a mod");
}
