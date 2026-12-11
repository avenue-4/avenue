//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_construction.rs"]
mod behaviour_construction;
#[path = "behaviour_occupant.rs"]
mod behaviour_occupant;
#[path = "behaviour_occupant_filters.rs"]
mod behaviour_occupant_filters;
#[path = "behaviour_prop.rs"]
mod behaviour_prop;
#[path = "command.rs"]
mod command;
#[path = "contract_sl.rs"]
mod contract_sl;
#[path = "linear_random_iterator.rs"]
mod linear_random_iterator;
#[path = "load_save.rs"]
mod load_save;
#[path = "load_save_help.rs"]
mod load_save_help;
#[path = "load_save_help_extra.rs"]
mod load_save_help_extra;
#[path = "mem_stream.rs"]
mod mem_stream;
#[path = "sim_grid.rs"]
mod sim_grid;
#[path = "sl_buffer.rs"]
mod sl_buffer;
#[path = "spiral_iterator.rs"]
mod spiral_iterator;
#[path = "string_detokenizer.rs"]
mod string_detokenizer;
#[path = "texture_util.rs"]
mod texture_util;
#[path = "utility.rs"]
mod utility;
#[path = "write_entry.rs"]
mod write_entry;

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
