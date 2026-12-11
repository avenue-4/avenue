//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "dbpf_adversarial_corpus.rs"]
mod dbpf_adversarial_corpus;
#[path = "dbpf_diff_common.rs"]
mod dbpf_diff_common;
#[path = "dbpf_differential.rs"]
mod dbpf_differential;
#[path = "fast_compression.rs"]
mod fast_compression;
#[path = "prop_pox_large_records.rs"]
mod prop_pox_large_records;
#[path = "real_dat.rs"]
mod real_dat;
#[path = "refpack_differential.rs"]
mod refpack_differential;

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
