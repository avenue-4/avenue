//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

// Each test file declares the shared helper modules it uses, so in this one-binary harness a helper file is
// loaded once per test file that needs it.
#![allow(clippy::duplicate_mod)]

#[path = "behaviour_brushes.rs"]
mod behaviour_brushes;
#[path = "behaviour_heights.rs"]
mod behaviour_heights;
#[path = "behaviour_lifecycle.rs"]
mod behaviour_lifecycle;
#[path = "behaviour_save.rs"]
mod behaviour_save;
#[path = "behaviour_water.rs"]
mod behaviour_water;
#[path = "contract_messages.rs"]
mod contract_messages;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &[];
    // The current directory of a test is its package (cargo test, nextest).
    for e in std::fs::read_dir("tests").unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
            && !helpers.contains(&stem)
        {
            assert!(src.contains(&format!("mod {stem};")), "tests/{name} is not listed in tests/it.rs");
        }
    }
}
