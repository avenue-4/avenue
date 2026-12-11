//! B0413: the Mac re-release reportedly corrupts memory and crashes above a few hundred plugin files/folders ("even with 200 empty subfolders", NAM team 2014).
//! Directory listing collects entries into a growable `Vec` with no fixed buffer or entry limit, so it must keep working well past the reported thresholds.
//! The `reserve(256)` call is only a capacity hint for the recursion path string, and the recursion counter tracks depth, not the number of entries.
use std::collections::BTreeSet;
use std::path::PathBuf;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("avenue-plugin-count-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn recursive_listing_survives_hundreds_of_files_and_folders() {
    let d = dir();
    // The app's plugin directories all end with '/'.
    let root = format!("{}/", d.display());
    let mut expected_dat = BTreeSet::new();
    // 300 .dat files in 10 folders, each with a nested subfolder of 3 more.
    for i in 0..10 {
        let pack = format!("pack{i}");
        std::fs::create_dir_all(d.join(&pack).join("sub")).unwrap();
        for j in 0..30 {
            let name = format!("{pack}/f{j}.dat");
            std::fs::write(d.join(&name), b"x").unwrap();
            expected_dat.insert(format!("{root}{name}"));
        }
        for j in 0..3 {
            let name = format!("{pack}/sub/n{j}.dat");
            std::fs::write(d.join(&name), b"x").unwrap();
            expected_dat.insert(format!("{root}{name}"));
        }
        // A non-plugin file: filtered out by "*.dat", listed by "*".
        std::fs::write(d.join(format!("{pack}/readme.txt")), b"x").unwrap();
    }
    // The report crashes "even with 200 empty subfolders": go past it.
    for i in 0..210 {
        std::fs::create_dir_all(d.join(format!("empty{i}"))).unwrap();
    }

    let mut list = Vec::new();
    avenue::res::read_directory_file_entries_recursive(&root, "*.dat", &mut list);
    let got: BTreeSet<String> = list.iter().cloned().collect();
    assert_eq!(got.len(), list.len(), "no duplicates");
    assert_eq!(got, expected_dat, "all 330 .dat files, full paths, nothing else");

    // The default filter lists the 10 .txt files too (330 + 10).
    let mut all = Vec::new();
    avenue::res::read_directory_file_entries_recursive(&root, "*", &mut all);
    assert_eq!(all.len(), 340);

    let _ = std::fs::remove_dir_all(&d);
}
