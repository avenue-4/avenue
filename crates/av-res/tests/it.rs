//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_command_parser.rs"]
mod behaviour_command_parser;
#[path = "behaviour_exemplar.rs"]
mod behaviour_exemplar;
#[path = "command_parser_arguments.rs"]
mod command_parser_arguments;
#[path = "command_parser_builtin_commands.rs"]
mod command_parser_builtin_commands;
#[path = "file_parser.rs"]
mod file_parser;
#[path = "parse_values.rs"]
mod parse_values;
#[path = "property_view_helpers.rs"]
mod property_view_helpers;
#[path = "res_exemplar_cohort_serial_t_res_03.rs"]
mod res_exemplar_cohort_serial_t_res_03;
#[path = "resource_catalog_view_register_types.rs"]
mod resource_catalog_view_register_types;
#[path = "response_curve_from_key_lib19.rs"]
mod response_curve_from_key_lib19;
#[path = "rm_slots_key_filter.rs"]
mod rm_slots_key_filter;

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
