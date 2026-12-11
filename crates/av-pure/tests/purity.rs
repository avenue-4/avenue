//! av-pure must stay buildable for wasm32: no dependencies and no operating-system services.

use std::path::Path;

/// Behaviour: the manifest declares no normal, build or per-target dependency.
/// Why: any of them could pull `framework`, `libc` or `rayon` into the wasm32 mods.
#[test]
fn the_manifest_declares_no_dependencies() {
    let manifest = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let mut section = "";
    let mut found = Vec::new();
    for line in manifest.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.starts_with('[') {
            assert!(
                !line.contains("target.") && !line.contains("build-dependencies") && !line.contains("dependencies."),
                "unexpected dependency table {line}"
            );
            section = line;
        } else if section == "[dependencies]" {
            found.push(line.to_owned());
        }
    }
    assert_eq!(found, [] as [String; 0]);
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
            files += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for banned in ["std::fs", "std::thread", "std::time", "std::process", "std::net", "std::env", "extern \""] {
                assert!(!text.contains(banned), "{} uses {banned}", path.display());
            }
        }
    }
    assert!(files >= 5, "expected lib, cast, collections, rect and path, found {files} files");
}
