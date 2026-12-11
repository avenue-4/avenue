//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_earthquake.rs"]
mod behaviour_earthquake;
#[path = "behaviour_fire.rs"]
mod behaviour_fire;
#[path = "behaviour_layer.rs"]
mod behaviour_layer;
#[path = "behaviour_managers.rs"]
mod behaviour_managers;
#[path = "behaviour_toxic_volcano.rs"]
mod behaviour_toxic_volcano;
#[path = "contract.rs"]
mod contract;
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
