//! Exercises directory listing through [`DirectoryListing`]: construction, entry filtering, reading entries, fetching the nth entry, collecting matching entries into a string list, and checking whether any entry matches a pattern. The directories are ones the test writes itself.
//! Listing order depends on the file system, so entries are compared sorted.
use framework::directory::{DirectoryListing, EntryKind};
use std::path::PathBuf;

fn root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc4_rzdir_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let ok = d.join("ok");
    std::fs::create_dir_all(ok.join("sub")).unwrap();
    std::fs::create_dir_all(ok.join("sub.lua")).unwrap();
    for f in ["a.lua", "B.LUA", "c.txt", "d.lua", "zz.Lua", ".hidden.lua"] {
        std::fs::write(ok.join(f), b"x").unwrap();
    }
    d
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// `ReadDirectoryEntries` with a filter: "*" matches everything, patterns match
/// case-insensitively, the two flags add "." and "..", an empty or unmatched filter fails.
#[test]
fn read_directory_entries_filters_and_dots() {
    let r = root("filters");
    let ok = format!("{}/ok", r.display());
    let read = |dir: &str, filter: &str, dots: bool, dotdot: bool| {
        let mut d = DirectoryListing::new(dir, false, dotdot, dots);
        d.set_filter(filter, true);
        let ret = d.read_directory_entries();
        let n = d.directory_entry_count();
        let list = (0..n)
            .map(|i| {
                let e = d.get_nth_entry(i).unwrap();
                format!("{}{}", e.name, if e.kind == EntryKind::File { "" } else { "/" })
            })
            .collect();
        (ret, sorted(list))
    };
    let all = [".hidden.lua", "B.LUA", "a.lua", "c.txt", "d.lua", "sub/", "sub.lua/", "zz.Lua"];
    let with = |extra: &[&str]| sorted(all.iter().chain(extra).map(std::string::ToString::to_string).collect());
    assert_eq!(read(&ok, "*", true, true), (true, with(&["./", "../"])));
    assert_eq!(read(&ok, "*", false, false), (true, with(&[])));
    assert_eq!(read(&format!("{ok}/"), "*", false, true), (true, with(&["../"])));
    assert_eq!(
        read(&ok, "*.lua", true, true),
        (true, sorted([".hidden.lua", "B.LUA", "a.lua", "d.lua", "sub.lua/", "zz.Lua"].map(String::from).to_vec()))
    );
    assert_eq!(read(&ok, "", true, false), (true, with(&["./"])));
    assert!(!read(&ok, "x*", true, true).0);
    assert_eq!(read(&ok, ".", true, true), (true, vec!["./".to_string()]));
    assert!(!read(&format!("{}/none", r.display()), "*", true, true).0);
    let _ = std::fs::remove_dir_all(&r);
}

/// `ReadDirectorySpecificEntriesIntoStringList`: the flags select files (8), directories (4),
/// ".." (2) and "." (1).
#[test]
fn specific_entries_into_string_list() {
    let r = root("list");
    let ok = format!("{}/ok", r.display());
    let list = |dir: &str, filter: &str, flags: u32| {
        let mut d = DirectoryListing::new(dir, false, false, false);
        d.set_filter(filter, false);
        let mut out = Vec::new();
        let ret = d.read_directory_specific_entries_into_string_list(&mut out, flags);
        (ret, sorted(out))
    };
    let v = |a: &[&str]| sorted(a.iter().map(std::string::ToString::to_string).collect());
    assert_eq!(list(&ok, "*.lua", 8), (true, v(&[".hidden.lua", "B.LUA", "a.lua", "d.lua", "zz.Lua"])));
    assert_eq!(list(&ok, "*.lua", 4), (true, v(&["sub.lua"])));
    assert_eq!(list(&ok, "*", 15).1.len(), 10);
    assert_eq!(list(&ok, "*", 4), (true, v(&["sub", "sub.lua"])));
    assert_eq!(list(&ok, "*", 7), (true, v(&[".", "..", "sub", "sub.lua"])));
    assert_eq!(list(&ok, "*", 2), (true, v(&[".."])));
    assert_eq!(list(&format!("{}/none", r.display()), "*", 8), (false, vec![]));
    let _ = std::fs::remove_dir_all(&r);
}

/// `DoesAnyEntryExistThatMatchesPattern` takes directory plus pattern, case-insensitive.
#[test]
fn any_entry_matches_pattern() {
    let r = root("any");
    let ok = format!("{}/ok/", r.display());
    assert!(DirectoryListing::does_any_entry_exist_that_matches_pattern(&format!("{ok}*.LUA")));
    assert!(!DirectoryListing::does_any_entry_exist_that_matches_pattern(&format!("{ok}*.none")));
    assert!(!DirectoryListing::does_any_entry_exist_that_matches_pattern(&format!("{}/none/*", r.display())));
    let _ = std::fs::remove_dir_all(&r);
}
