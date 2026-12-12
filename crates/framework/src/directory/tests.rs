use super::*;
use std::fs;

#[test]
fn test_does_directory_exist() {
    let temp = std::env::temp_dir();
    assert!(DirectoryListing::does_directory_exist(temp.to_str().expect("a UTF-8 temporary folder")));
    assert!(!DirectoryListing::does_directory_exist("/nonexistent_dir_xyz"));
}

#[test]
fn test_create_and_remove_directory() {
    let test_dir = "/tmp/sc4_rust_test_dir_rz";
    let _ = fs::remove_dir(test_dir);

    assert!(DirectoryListing::create_directory(test_dir));
    assert!(DirectoryListing::does_directory_exist(test_dir));
    assert!(DirectoryListing::remove_directory(test_dir));
    assert!(!DirectoryListing::does_directory_exist(test_dir));
}

#[test]
fn test_split_directory_path() {
    let result = DirectoryListing::split_directory_path("/usr/local/bin");
    assert_eq!(result, Some(("/usr/local".to_string(), "bin".to_string())));
}

/// A folder holding one file lists it. The folder is made under the system's temporary folder:
/// "/tmp" exists only on the Mac and Linux, and need not hold anything.
#[test]
fn test_read_tmp() {
    let own = std::env::temp_dir().join(format!("framework-dir-read-{}", std::process::id()));
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("a.txt"), b"x").unwrap();
    let dir = DirectoryListing::new(&own.to_string_lossy(), true, false, false);
    let _ = fs::remove_dir_all(&own);
    assert_eq!(dir.directory_entry_count(), 1);
    assert!(dir.does_directory_list_contain_entry("a.txt"));
}

/// On Windows '\' separates folders as '/' does (the Windows game's file calls take both): a
/// path ending in '\' gets no '/' after it, and a find spec split at its last '\' lists the
/// folder. On the Mac and Linux '\' is a name byte, so a '/' is appended.
#[test]
fn a_backslash_ends_the_path_only_on_windows() {
    let own = std::env::temp_dir().join(format!("framework-dir-backslash-{}", std::process::id()));
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("b.txt"), b"x").unwrap();
    let path = format!("{}\\", own.to_string_lossy());
    let dir = DirectoryListing::new(&path, cfg!(windows), false, false);
    let shown = dir.path().to_string_lossy().into_owned();
    let found = file_find_first(&format!("{path}*.txt")).map(|f| f.name.clone());
    let _ = fs::remove_dir_all(&own);
    if cfg!(windows) {
        assert_eq!(shown, path);
        assert!(dir.does_directory_list_contain_entry("b.txt"));
        assert_eq!(found.as_deref(), Some("b.txt"));
    } else {
        assert_eq!(shown, format!("{path}/"));
        assert_eq!(found, None, "the pattern holds the '\\' and matches nothing in the parent folder");
    }
}

#[test]
fn test_include_special_dirs() {
    let dir = DirectoryListing::new("/tmp", true, true, true);
    assert!(dir.does_directory_list_contain_entry("."));
    assert!(dir.does_directory_list_contain_entry(".."));
}
