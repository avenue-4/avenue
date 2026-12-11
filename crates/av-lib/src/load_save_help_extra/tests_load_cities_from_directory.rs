//! `load_cities_from_directory` is a plain static function that the Import City dialog calls when it attaches.
//! It was once behind an inject hook that nothing installed, so opening the dialog panicked. These tests call the function directly, with no hook installed, and pin its directory walk.
use super::*;
use std::cell::RefCell;

fn temp_dir(tag: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4lib_lcfd_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // The original appends the file name to the directory string as given: it ends with a separator.
    format!("{}/", d.display())
}

/// The original returns false when `DoesDirectoryExist` fails (the downloads folder may not exist yet) and
/// does not touch the output list.
#[test]
fn missing_directory_returns_false_and_reads_nothing() {
    let mut out = Vec::new();
    let calls = RefCell::new(0);
    let read = |_: &EngineString| -> Option<Rc<dyn RegionalCityInterface>> {
        *calls.borrow_mut() += 1;
        None
    };
    assert!(!load_cities_from_directory_with(&mut out, "/nonexistent/sc4lib_lcfd_missing/", &read));
    assert_eq!(*calls.borrow(), 0);
    assert!(out.is_empty());
}

/// Only files whose extension is exactly `.sc4` are read, compared case-sensitively.
/// The walk needs no hook, which is what the Import City dialog requires.
#[test]
fn only_dot_files_are_read() {
    let dir = temp_dir("ext");
    for n in ["a.sc4", "b.SC4", "c.sc4.bak", "d.txt", "e"] {
        std::fs::write(format!("{dir}{n}"), b"x").unwrap();
    }
    std::fs::create_dir_all(format!("{dir}sub.sc4")).unwrap(); // a directory entry is not a file (type 8)
    let seen = RefCell::new(Vec::new());
    let read = |p: &EngineString| -> Option<Rc<dyn RegionalCityInterface>> {
        seen.borrow_mut().push(p.as_str().to_string());
        None // no city: nothing is pushed
    };
    let mut out = Vec::new();
    assert!(load_cities_from_directory_with(&mut out, &dir, &read));
    assert_eq!(*seen.borrow(), vec![format!("{dir}a.sc4")]);
    assert!(out.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An empty directory still returns true (the found path), with nothing read.
#[test]
fn empty_directory_returns_true() {
    let dir = temp_dir("empty");
    let mut out = Vec::new();
    let read = |_: &EngineString| -> Option<Rc<dyn RegionalCityInterface>> { panic!("nothing to read") };
    assert!(load_cities_from_directory_with(&mut out, &dir, &read));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The public entry (the one `OnAttach` calls) works without any installed hook: a missing directory is a
/// plain false, not the old "cSC4Region not installed" panic.
#[test]
fn public_entry_needs_no_installed_hook() {
    let mut out = Vec::new();
    assert!(!load_cities_from_directory(&mut out, "/nonexistent/sc4lib_lcfd_missing/"));
}
