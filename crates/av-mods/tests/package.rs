//! A package is a zip with a manifest, optionally the wasm code, and content files.

use std::io::Write;
use std::path::{Path, PathBuf};

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{ModError, ModKind, Package, PackageError};
use zip::write::SimpleFileOptions;

const WASM_MANIFEST: &str = "id = \"pkg\"\nname = \"Pkg\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n";
const CONTENT_MANIFEST: &str = "id = \"pkg\"\nname = \"Pkg\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";
/// The SHA-256 of the three bytes `abc`.
const ABC_HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn pack(dir: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join(format!("pkg.{PACKAGE_EXTENSION}"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("create"));
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    path
}

fn package_error(result: Result<Package, ModError>) -> PackageError {
    match result {
        Err(ModError::Package { source, .. }) => source,
        other => panic!("expected a package error, got {other:?}"),
    }
}

#[test]
fn a_package_with_a_manifest_and_two_data_files_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(
        dir.path(),
        &[("data/b.bin", b"second"), (MANIFEST_FILE, CONTENT_MANIFEST.as_bytes()), ("data/a.bin", b"first")],
    );
    let package = Package::open(&path).expect("opens");
    assert_eq!(package.path(), path);
    assert_eq!(package.manifest().id.as_str(), "pkg");
    assert_eq!(package.manifest().kind, ModKind::Content);
    assert_eq!(package.read("data/a.bin").unwrap(), b"first");
    assert_eq!(package.read("data/b.bin").unwrap(), b"second");
}

#[test]
fn content_names_are_in_byte_order_without_the_manifest_and_the_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(
        dir.path(),
        &[
            ("b.txt", b"1"),
            (MANIFEST_FILE, WASM_MANIFEST.as_bytes()),
            (WASM_FILE, b"code"),
            ("B.txt", b"2"),
            ("a/z.txt", b"3"),
            ("a.txt", b"4"),
        ],
    );
    let package = Package::open(&path).unwrap();
    assert_eq!(package.content_names(), ["B.txt", "a.txt", "a/z.txt", "b.txt"]);
}

#[test]
fn reading_a_missing_entry_is_an_io_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let package = Package::open(&pack(dir.path(), &[(MANIFEST_FILE, CONTENT_MANIFEST.as_bytes())])).unwrap();
    assert!(matches!(package.read("nope"), Err(PackageError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
}

#[test]
fn a_package_without_a_manifest_is_missing_its_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(dir.path(), &[("only.txt", b"x")]);
    assert!(matches!(package_error(Package::open(&path)), PackageError::MissingManifest));
}

#[test]
fn a_broken_manifest_is_a_manifest_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(dir.path(), &[(MANIFEST_FILE, b"id = ")]);
    assert!(matches!(Package::open(&path), Err(ModError::Manifest { .. })));
}

#[test]
fn a_file_that_is_not_a_zip_is_not_a_zip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("fake.{PACKAGE_EXTENSION}"));
    std::fs::write(&path, b"this is not a zip").unwrap();
    assert!(matches!(package_error(Package::open(&path)), PackageError::NotAZip(_)));
}

#[test]
fn a_file_that_does_not_exist_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent");
    assert!(matches!(package_error(Package::open(&missing)), PackageError::Io(_)));
}

#[test]
fn a_wasm_mod_with_no_code_has_no_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(dir.path(), &[(MANIFEST_FILE, WASM_MANIFEST.as_bytes())]);
    let package = Package::open(&path).unwrap();
    assert!(matches!(package.read_code(), Err(PackageError::MissingCode)));
}

#[test]
fn the_code_is_read_when_there_is_no_hash() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(dir.path(), &[(MANIFEST_FILE, WASM_MANIFEST.as_bytes()), (WASM_FILE, b"abc")]);
    assert_eq!(Package::open(&path).unwrap().read_code().unwrap(), b"abc");
}

#[test]
fn the_code_is_read_when_the_hash_matches() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = format!("{WASM_MANIFEST}[wasm]\nsha256 = \"{ABC_HASH}\"\n");
    let path = pack(dir.path(), &[(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, b"abc")]);
    assert_eq!(Package::open(&path).unwrap().read_code().unwrap(), b"abc");
}

#[test]
fn a_wrong_hash_is_a_mismatch_naming_both_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = format!("{WASM_MANIFEST}[wasm]\nsha256 = \"{ABC_HASH}\"\n");
    let path = pack(dir.path(), &[(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, b"abd")]);
    match Package::open(&path).unwrap().read_code() {
        Err(PackageError::HashMismatch { expected, found }) => {
            assert_eq!(expected, ABC_HASH);
            assert_ne!(found, ABC_HASH);
            assert_eq!(found.len(), 64);
        }
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
}

#[test]
fn extracting_a_package_writes_its_content_files_in_their_folders_and_empties_the_target_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = pack(
        dir.path(),
        &[(MANIFEST_FILE, CONTENT_MANIFEST.as_bytes()), ("plugin.dat", b"dbpf"), ("sub/extra.dat", b"more")],
    );
    let package = Package::open(&path).expect("opens");
    let target = dir.path().join("out");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("stale.dat"), b"old").unwrap();
    package.extract_to(&target).expect("extracts");
    assert_eq!(std::fs::read(target.join("plugin.dat")).unwrap(), b"dbpf");
    assert_eq!(std::fs::read(target.join("sub").join("extra.dat")).unwrap(), b"more");
    assert!(!target.join("stale.dat").exists(), "a stale file of an older version does not stay");
    assert!(!target.join(MANIFEST_FILE).exists(), "the manifest is not content");
}

#[test]
fn an_entry_that_would_leave_the_target_folder_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path =
        pack(dir.path(), &[(MANIFEST_FILE, CONTENT_MANIFEST.as_bytes()), ("ok.dat", b"1"), ("../evil.dat", b"2")]);
    let package = Package::open(&path).expect("opens");
    let target = dir.path().join("out");
    assert!(matches!(package.extract_to(&target), Err(PackageError::UnsafeEntry(name)) if name == "../evil.dat"));
    assert!(!target.exists(), "nothing was unpacked");
    assert!(!dir.path().join("evil.dat").exists());
}
