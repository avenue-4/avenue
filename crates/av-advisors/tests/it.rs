//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_advice.rs"]
mod behaviour_advice;
#[path = "behaviour_advisor_advices.rs"]
mod behaviour_advisor_advices;
#[path = "behaviour_advisor_base.rs"]
mod behaviour_advisor_base;
#[path = "behaviour_city_advisors.rs"]
mod behaviour_city_advisors;
#[path = "behaviour_finance.rs"]
mod behaviour_finance;
#[path = "behaviour_safety.rs"]
mod behaviour_safety;
#[path = "behaviour_support.rs"]
mod behaviour_support;
#[path = "behaviour_system.rs"]
mod behaviour_system;
#[path = "window_ids_are_not_messages.rs"]
mod window_ids_are_not_messages;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &["my_sim_move_in_o1_05/stubs"];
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
#[path = "advice_api.rs"]
mod advice_api;
#[path = "load_advisor.rs"]
mod load_advisor;
#[path = "orphan_ids.rs"]
mod orphan_ids;
#[path = "tutorial_system_do_message.rs"]
mod tutorial_system_do_message;
