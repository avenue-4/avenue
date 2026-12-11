//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_components.rs"]
mod behaviour_components;
#[path = "behaviour_lifecycle.rs"]
mod behaviour_lifecycle;
#[path = "behaviour_manager.rs"]
mod behaviour_manager;
#[path = "behaviour_parser.rs"]
mod behaviour_parser;
#[path = "behaviour_resource.rs"]
mod behaviour_resource;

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
