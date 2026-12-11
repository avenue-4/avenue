//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_ambience.rs"]
mod behaviour_ambience;
#[path = "behaviour_director.rs"]
mod behaviour_director;
#[path = "behaviour_filters.rs"]
mod behaviour_filters;
#[path = "behaviour_fire.rs"]
mod behaviour_fire;
#[path = "behaviour_scape.rs"]
mod behaviour_scape;
#[path = "behaviour_sound_manager.rs"]
mod behaviour_sound_manager;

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
