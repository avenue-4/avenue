//! avenue-dbpf must stay buildable for wasm32 and publishable on its own: no dependency and no operating-system
//! services.

use std::path::Path;

/// The lines of the `table` table (`[dependencies]`, `[dev-dependencies]`); panics on any other kind of non-dev
/// dependency table.
fn dependencies(crate_dir: &Path, table: &str) -> Vec<String> {
    let manifest = std::fs::read_to_string(crate_dir.join("Cargo.toml")).unwrap();
    let mut section = "";
    let mut found = Vec::new();
    for line in manifest.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.starts_with('[') {
            assert!(
                !line.contains("target.") && !line.contains("build-dependencies") && !line.contains("dependencies."),
                "unexpected dependency table {line}"
            );
            section = line;
        } else if section == table {
            found.push(line.to_owned());
        }
    }
    found
}

/// Behaviour: the crate has no non-dev dependency at all.
/// Why: `framework`, `libc` and `rayon` cannot go into the wasm32 mods, and a crates.io package cannot carry a
/// path dependency.
#[test]
fn the_crate_has_no_dependency() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(dependencies(here, "[dependencies]"), [] as [String; 0]);
}

/// Behaviour: the crate has no dev-dependency either.
/// Why: `framework` and `persist` depend on this crate; a dev-dependency back on them would make a cycle.
#[test]
fn the_crate_has_no_dev_dependency() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(dependencies(here, "[dev-dependencies]"), [] as [String; 0]);
}

/// Behaviour: no source file names the file system, threads, clocks, processes or the network.
#[test]
fn the_sources_use_no_operating_system_service() {
    let mut pending = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files = 0;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            // Unit tests may read fixtures; the shipped sources may not.
            if path.file_name().is_some_and(|n| n == "tests.rs") {
                continue;
            }
            files += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for banned in ["std::fs", "std::thread", "std::time", "std::process", "std::net", "std::env", "framework"] {
                assert!(!text.contains(banned), "{} uses {banned}", path.display());
            }
        }
    }
    assert!(files >= 6, "expected lib, cast, collections, dbpf, dbpf_writer and refpack, found {files} files");
}
