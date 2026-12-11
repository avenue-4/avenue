//! Builds real signed source packages from the fixture crates, as the registry publishes them.
//!
//! A package is a gzip'd tar of `avenue-source.toml`, `mod.toml`, `src.tar` (the crate's files) and an empty
//! `deps/` (the fixtures have no dependencies). Its listing is signed with the fixed test seed, whose public key
//! the launcher trusts when built with the `test-keys` feature.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use avenue_launcher_lib::native_build::verify::{SourceListing, Trust, key_id, source_message};
use ed25519_dalek::{Signer, SigningKey};
use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};

/// The commit the fixtures claim to come from.
pub const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A packed fixture.
pub struct Packed {
    pub package: PathBuf,
    pub listing: SourceListing,
}

/// The fixture crate `name` under `tests/fixtures`.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Every file under `dir` (but `target/`), relative, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.unwrap();
        let rel = entry.path().strip_prefix(dir).unwrap();
        if rel.components().next().is_some_and(|c| c.as_os_str() == "target") || !entry.file_type().is_file() {
            continue;
        }
        out.push(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
    }
    out
}

/// A tar of `entries` (`name`, `None` for a directory or the file bytes), with fixed modes and no times.
fn tar(entries: &[(String, Option<Vec<u8>>)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_mtime(0);
        match data {
            Some(bytes) => {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                header.set_size(bytes.len() as u64);
                builder.append_data(&mut header, name, &bytes[..]).unwrap();
            }
            None => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_size(0);
                builder.append_data(&mut header, name, &[][..]).unwrap();
            }
        }
    }
    builder.into_inner().unwrap()
}

/// Packs the fixture crate in `fixture_dir` into `<out>/<id>-<version>.tar.gz` and signs its listing.
pub fn pack_source(fixture_dir: &Path, out: &Path) -> Packed {
    let read = |name: &str| fs::read(fixture_dir.join(name)).unwrap();
    let mod_toml: toml::Table = toml::from_str(&String::from_utf8(read("mod.toml")).unwrap()).unwrap();
    let cargo_toml: toml::Table = toml::from_str(&String::from_utf8(read("Cargo.toml")).unwrap()).unwrap();
    let id = mod_toml["id"].as_str().unwrap().to_owned();
    let version = mod_toml["version"].as_str().unwrap().to_owned();
    let package = cargo_toml["package"]["name"].as_str().unwrap().to_owned();
    let lib = package.replace('-', "_");

    let mut src_entries: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    for file in files(fixture_dir) {
        let mut parent = Path::new(&file).parent();
        while let Some(p) = parent.filter(|p| !p.as_os_str().is_empty()) {
            dirs.insert(format!("{}/", p.to_string_lossy()));
            parent = p.parent();
        }
        src_entries.push((file.clone(), Some(fs::read(fixture_dir.join(&file)).unwrap())));
    }
    let mut all: Vec<_> = dirs.into_iter().map(|d| (d, None)).collect();
    all.extend(src_entries);
    let src_tar = tar(&all);
    let tree_sha256 = sha256(&src_tar);

    let manifest = format!(
        "format = 1\nid = \"{id}\"\nversion = \"{version}\"\ncommit = \"{COMMIT}\"\nrepo_path = \"\"\n\
         tree_sha256 = \"{tree_sha256}\"\nlock_sha256 = \"{}\"\nabi = 1\npackage = \"{package}\"\nlib = \"{lib}\"\n\
         toolchain_min = \"1.85.0\"\n",
        sha256(&read("Cargo.lock"))
    );
    let outer = tar(&[
        ("avenue-source.toml".into(), Some(manifest.into_bytes())),
        ("mod.toml".into(), Some(read("mod.toml"))),
        ("src.tar".into(), Some(src_tar)),
        ("deps/".into(), None),
        ("deps/registry/".into(), None),
        ("deps/vendor/".into(), None),
    ]);
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&outer).unwrap();
    let bytes = gz.finish().unwrap();
    fs::create_dir_all(out).unwrap();
    let path = out.join(format!("{id}-{version}.tar.gz"));
    fs::write(&path, &bytes).unwrap();

    let key = SigningKey::from_bytes(&[7u8; 32]);
    let mut listing = SourceListing {
        id,
        version,
        url: String::new(),
        sha256: sha256(&bytes),
        size: bytes.len() as u64,
        signature: String::new(),
        signing_key_id: key_id(key.verifying_key().as_bytes()),
        commit: COMMIT.into(),
        repo_url: "https://example.invalid/fixture".into(),
        repo_path: String::new(),
        tree_sha256,
        abi: 1,
        toolchain_min: "1.85.0".into(),
        trust: Trust::Official,
        dependencies: 0,
        build_scripts: 0,
        proc_macros: 0,
    };
    listing.signature = hex::encode(key.sign(&source_message(&listing).unwrap()).to_bytes());
    Packed { package: path, listing }
}
