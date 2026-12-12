//! The official mods as the registry publishes them: copies of their `mod.toml` and `locales/` under
//! `tests/fixtures/official/<id>/`, taken from the 0.0.1 packages on mods.avenue4.dev. Every one must parse and
//! install through the registry's install path, and the launcher's capability list must stay the engine's.
//!
//! `AVENUE_OFFICIAL_PACKAGES=<dir>` (a folder of downloaded `<id>.citymod` files) also installs the real packages:
//! `cargo test --test official_manifests -- --ignored`.

use std::io::Write;
use std::path::{Path, PathBuf};

use avenue_launcher_lib::mods::{self, CAPABILITIES, CAPABILITY_ALIASES};
use avenue_launcher_lib::registry::{self, Listing};
use sha2::{Digest, Sha256};

/// The official mods and the capabilities each published package declares.
const OFFICIAL: &[(&str, &[&str])] = &[
    ("autosave", &["persistence", "ui"]),
    ("community_fixes", &["rules", "sim-read", "sim-write", "world-write", "ui", "lots"]),
    (
        "giant_city",
        &["rules", "world-write", "world-edit-bulk", "networks", "lots", "sim-write", "persistence", "sim-read", "ui"],
    ),
    ("visual_clarity", &["render-hints"]),
];

fn fixture(id: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/official").join(id)
}

fn repo_file(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A `.citymod` of the fixture `id`: its `mod.toml`, its `locales/` and a stand-in `mod.wasm`.
fn package(id: &str) -> Vec<u8> {
    let dir = fixture(id);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("mod.toml", opts).unwrap();
    zip.write_all(&std::fs::read(dir.join("mod.toml")).unwrap()).unwrap();
    let mut locales: Vec<_> = std::fs::read_dir(dir.join("locales")).unwrap().map(|e| e.unwrap().path()).collect();
    locales.sort();
    for locale in locales {
        zip.start_file(format!("locales/{}", locale.file_name().unwrap().to_string_lossy()), opts).unwrap();
        zip.write_all(&std::fs::read(&locale).unwrap()).unwrap();
    }
    zip.start_file("mod.wasm", opts).unwrap();
    zip.write_all(b"\0asm\x01\0\0\0").unwrap();
    zip.finish().unwrap().into_inner()
}

/// Installs `bytes` as the registry install does (digest, listing, then the file), then records the player's
/// confirmation and turns the mod on, as `install_flow::install_inspected` does.
fn install(bytes: &[u8], id: &str, version: &str, root: &Path) -> mods::Manifest {
    let sha = hex::encode(Sha256::digest(bytes));
    let listing = Listing { id, version };
    let shown = registry::inspect_package(bytes, &sha, Some(&sha), listing).unwrap_or_else(|e| panic!("{id}: {e}"));
    let mods_dir = root.join("Mods");
    let settings_dir = root.join("ModSettings");
    std::fs::create_dir_all(&settings_dir).unwrap();
    let (manifest, installed) = registry::verify_and_install(bytes, &sha, Some(&sha), listing, &mods_dir)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    assert_eq!(manifest.consent_key, shown.consent_key, "{id}: the installed package is the one shown");
    assert_eq!(installed.sha256, sha);
    let enabled =
        mods::confirm_install(None, &mods_dir, &settings_dir, &manifest).unwrap_or_else(|e| panic!("{id}: {e}"));
    assert!(enabled, "{id}: a sandboxed mod the player confirmed is turned on");
    let list = mods::list(None, &mods_dir, &settings_dir, true);
    assert!(list.problems.is_empty(), "{id}: {:?}", list.problems);
    let info = mods::find(&list, id).unwrap();
    assert!(info.enabled && !info.needs_confirmation, "{id}: listed on and confirmed");
    manifest
}

/// Behaviour: each published official manifest parses, with its capabilities as written and its locales clean.
#[test]
fn every_official_manifest_parses() {
    for (id, capabilities) in OFFICIAL {
        let text = std::fs::read_to_string(fixture(id).join("mod.toml")).unwrap();
        let manifest = mods::parse_manifest(&text).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(manifest.id, *id);
        assert_eq!(manifest.capabilities.as_deref().unwrap(), *capabilities, "{id}");
    }
    let giant =
        mods::parse_manifest(&std::fs::read_to_string(fixture("giant_city").join("mod.toml")).unwrap()).unwrap();
    assert!(giant.breaks_original_saves, "\"beyond-original-size\" breaks some saves");
}

/// Behaviour: each official package installs through the registry's install path and is turned on.
#[test]
fn every_official_package_installs() {
    for (id, capabilities) in OFFICIAL {
        let root = tempdir(id);
        let manifest = install(&package(id), id, "0.0.1", &root);
        assert_eq!(manifest.capabilities.as_deref().unwrap(), *capabilities);
        assert!(manifest.locale_issues.is_empty(), "{id}: {:?}", manifest.locale_issues);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Behaviour: a capability the engine does not know is refused with its name, the known ones and what to do.
#[test]
fn an_unknown_capability_says_what_is_known() {
    let text =
        "id = \"x\"\nname = \"X\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"wasm\"\ncapabilities = [\"nope\"]\n";
    let error = mods::parse_manifest(text).unwrap_err();
    assert!(error.contains("unknown capability \"nope\""), "{error}");
    assert!(error.contains("rules") && error.contains("newer launcher"), "{error}");
    let aliased = text.replace("\"nope\"", "\"world_write\", \"world_edit_bulk\", \"world-write\"");
    let manifest = mods::parse_manifest(&aliased).unwrap();
    assert_eq!(manifest.capabilities.unwrap(), ["world-write", "world-edit-bulk"], "aliases take the engine's name");
}

/// The quoted names of `source` that follow `marker` on each line holding it.
fn quoted_after(source: &str, marker: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| line.split_once(marker).map(|(_, rest)| rest))
        .filter_map(|rest| rest.split('"').nth(1).map(str::to_owned))
        .collect()
}

/// Behaviour: the launcher knows exactly the engine's capabilities (`av_mods::manifest::Capability::name`) and its
/// other spellings (`#[serde(alias)]`), and the package scanner knows the same names.
#[test]
fn the_capability_list_is_the_engines() {
    let engine = repo_file("crates/av-mods/src/manifest.rs");
    let body = engine.split("pub const fn name(self)").nth(1).expect("Capability::name");
    let names = quoted_after(body.split("\n}\n").next().unwrap(), "Capability::");
    assert_eq!(CAPABILITIES, names, "launcher CAPABILITIES vs av_mods Capability::name");
    let enum_body = engine.split("pub enum Capability {").nth(1).unwrap().split("\n}\n").next().unwrap();
    let aliases = quoted_after(enum_body, "#[serde(alias = ");
    let ours: Vec<&str> = CAPABILITY_ALIASES.iter().map(|(alias, _)| *alias).collect();
    assert_eq!(ours, aliases, "launcher CAPABILITY_ALIASES vs av_mods #[serde(alias)]");
    for (alias, name) in CAPABILITY_ALIASES {
        assert_eq!(alias.replace('_', "-"), *name);
    }

    let scan = repo_file("crates/avenue-scan/src/manifest.rs");
    let list = scan.split("const CAPABILITIES: &[&str] = &[").nth(1).unwrap().split("];").next().unwrap();
    let mut scanned = quoted_after(list, "");
    scanned.sort();
    let mut expected: Vec<String> = names.iter().cloned().chain(aliases).collect();
    expected.sort();
    assert_eq!(scanned, expected, "avenue-scan CAPABILITIES vs av_mods");

    let permissions = repo_file("launcher/src/components/Permissions.tsx");
    for name in CAPABILITIES {
        let entry =
            if name.contains('-') { format!("\"{name}\": \"perm.cap_") } else { format!("  {name}: \"perm.cap_") };
        assert!(permissions.contains(&entry), "Permissions.tsx has no sentence for {name}");
    }
}

/// The real packages, downloaded into `AVENUE_OFFICIAL_PACKAGES`, install too.
#[test]
#[ignore = "needs AVENUE_OFFICIAL_PACKAGES, a folder of the downloaded official packages"]
fn downloaded_official_packages_install() {
    let dir = PathBuf::from(std::env::var("AVENUE_OFFICIAL_PACKAGES").expect("AVENUE_OFFICIAL_PACKAGES"));
    for (id, capabilities) in OFFICIAL {
        let bytes = std::fs::read(dir.join(format!("{id}.citymod"))).unwrap_or_else(|e| panic!("{id}: {e}"));
        let version = mods::read_manifest_from(std::io::Cursor::new(&bytes)).unwrap().version;
        let root = tempdir(id);
        let manifest = install(&bytes, id, &version, &root);
        assert_eq!(manifest.capabilities.as_deref().unwrap(), *capabilities);
        let _ = std::fs::remove_dir_all(&root);
    }
}

fn tempdir(id: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("avenue-official-{id}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
