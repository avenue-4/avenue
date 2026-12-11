//! Build-speed guards over the whole workspace's sources. In av_test because av_test depends on every crate:
//! `tools/sc4 affected` selects it for any crate change, so these run in every gate.

/// No compile-time worktree path in any crate (`env!` of `CARGO_MANIFEST_DIR` or `CARGO_TARGET_TMPDIR`, in tests
/// too). kache, the shared compiler cache, keeps those variables absolute in its key, so one such `env!` makes the
/// crate (and, for a library, every crate above it) miss the cache in every new worktree: measured 77 of 231
/// units of `cargo check --workspace --tests` rebuilt in a fresh worktree before this rule.
///
/// Instead: a path relative to the current directory, which cargo test and nextest set to the package
/// (`"tests/fixtures/x.expected"`); `include_str!("../tests/x")` relative to the source file; in a macro that
/// includes from another crate, `av_derive::include_from_manifest_dir!`; a scratch directory under
/// `std::env::temp_dir()` with the process id.
/// A source line that reads a worktree path at compile time; text after `//` (comments, docs) does not count.
fn offending(line: &str) -> bool {
    // split so this file does not match itself
    let needles = [concat!("env!(\"CARGO_", "MANIFEST_DIR\")"), concat!("env!(\"CARGO_", "TARGET_TMPDIR\")")];
    let code = line.split("//").next().unwrap_or("");
    needles.iter().any(|n| code.contains(n))
}

#[test]
fn offending_lines() {
    let manifest = concat!("let p = concat!(env!(\"CARGO_", "MANIFEST_DIR\"), \"/tests/x\");");
    let tmp = concat!("let d = PathBuf::from(env!(\"CARGO_", "TARGET_TMPDIR\"));");
    assert!(offending(manifest) && offending(tmp));
    assert!(!offending(concat!("/// was env!(\"CARGO_", "MANIFEST_DIR\")")));
    assert!(!offending("let v = env!(\"CARGO_PKG_VERSION\");"));
    assert!(!offending("let p = \"tests/fixtures/x.expected\";"));
}

#[test]
fn no_compile_time_worktree_paths() {
    let root = std::path::Path::new("..");
    let mut hits = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                // build outputs and vendored C sources hold no Rust of ours
                if name != "target" && !name.starts_with('.') && name != "lua-5.0" {
                    todo.push(p);
                }
            } else if name.ends_with(".rs") {
                let src = std::fs::read_to_string(&p).unwrap_or_default();
                for (i, line) in src.lines().enumerate() {
                    if offending(line) {
                        hits.push(format!("{}:{}: {}", p.display(), i + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(hits.is_empty(), "compile-time worktree paths (see this test's doc comment):\n{}", hits.join("\n"));
}
