//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "atou32_hex.rs"]
mod atou32_hex;
#[path = "cmdline.rs"]
mod cmdline;
#[path = "director.rs"]
mod director;
// Unix only: the expected listings follow the Mac file system's rules (dot files, case).
#[path = "date.rs"]
mod date;
#[path = "date_today.rs"]
mod date_today;
#[cfg(unix)]
#[path = "directory.rs"]
mod directory;
#[path = "ini_enum_entries.rs"]
mod ini_enum_entries;
#[path = "ini_from_file.rs"]
mod ini_from_file;
#[path = "libcxx.rs"]
mod libcxx;
#[path = "libcxx_creation.rs"]
mod libcxx_creation;
#[path = "locale_invariance.rs"]
mod locale_invariance;
#[path = "make_file_name_valid.rs"]
mod make_file_name_valid;
#[path = "make_formatted_number.rs"]
mod make_formatted_number;
#[path = "message2.rs"]
mod message2;
#[path = "message_queue2.rs"]
mod message_queue2;
#[path = "persist_resource.rs"]
mod persist_resource;
#[path = "platform_mode.rs"]
mod platform_mode;
#[path = "refpack_vectors.rs"]
mod refpack_vectors;
#[path = "registry.rs"]
mod registry;
#[path = "resolve_path.rs"]
mod resolve_path;
#[path = "rgb_converter.rs"]
mod rgb_converter;
#[path = "sprintf.rs"]
mod sprintf;
// macOS only: it calls Darwin's confstr(_CS_DARWIN_USER_TEMP_DIR) and the fixture is the Mac's.
#[path = "rzofstream.rs"]
mod rzofstream;
#[path = "splitpath.rs"]
mod splitpath;
#[cfg(target_os = "macos")]
#[path = "temp_name.rs"]
mod temp_name;
#[path = "xglobal_strings.rs"]
mod xglobal_strings;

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
