//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_budget.rs"]
mod behaviour_budget;
#[path = "behaviour_mini_map.rs"]
mod behaviour_mini_map;
#[path = "behaviour_simulator.rs"]
mod behaviour_simulator;
#[path = "contract_simulator_service.rs"]
mod contract_simulator_service;
#[path = "credits.rs"]
mod credits;
#[path = "region_clouds_frame.rs"]
mod region_clouds_frame;
#[path = "video_preferences.rs"]
mod video_preferences;
#[path = "window_ids_are_not_messages.rs"]
mod window_ids_are_not_messages;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &[];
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
