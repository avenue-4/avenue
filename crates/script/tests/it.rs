//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "binary.rs"]
mod binary;
#[path = "fidelity.rs"]
mod fidelity;
#[path = "lua_compat.rs"]
mod lua_compat;
#[path = "lua_glue.rs"]
mod lua_glue;
#[path = "real_data.rs"]
mod real_data;
#[path = "script_server_edges.rs"]
mod script_server_edges;
#[path = "ui_script.rs"]
mod ui_script;
#[path = "ui_service_win.rs"]
mod ui_service_win;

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
