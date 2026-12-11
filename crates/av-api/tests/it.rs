//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

// Test fakes written against this crate's previous name, `av_iface`, still import it under that name, so this alias keeps them compiling.
extern crate av_api as av_iface;

#[path = "a4_records.rs"]
mod a4_records;
#[path = "f24_defaults.rs"]
mod f24_defaults;
#[path = "gz.rs"]
mod gz;
#[path = "types.rs"]
mod types;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    for e in std::fs::read_dir("tests").unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
        {
            assert!(src.contains(&format!("mod {stem};")), "tests/{name} is not listed in tests/it.rs");
        }
    }
}
#[path = "progress_message_id.rs"]
mod progress_message_id;
