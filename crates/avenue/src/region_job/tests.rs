//! The host side of region jobs on a temp `Regions/` folder: packing a region, publishing a job's files, the backup
//! of a folder written over and its restore when the swap fails.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use av_mods::site::RegionJobHost;
use avenue_mod_api::region_job::RegionFile;

use super::*;

/// `<root>/Regions/Src` with a region file, a city file and a file in a subfolder.
fn fixture() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().expect("a temp folder");
    let regions = root.path().join("Regions");
    let src = regions.join("Src");
    fs::create_dir_all(src.join("Sub")).expect("the region is made");
    fs::write(src.join("region.ini"), b"[Regional Settings]").expect("written");
    fs::write(src.join("City - a.sc4"), b"city").expect("written");
    fs::write(src.join("Sub").join("note.txt"), b"n").expect("written");
    (root, regions)
}

fn file(path: &str, bytes: &[u8]) -> RegionFile {
    RegionFile { path: path.to_owned(), bytes: bytes.to_vec() }
}

/// The names in `dir`, sorted (none for a folder that is not there).
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| entries.map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// Every file under `dir` as (relative path, bytes), sorted.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(&at).expect("readable") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(dir).expect("inside").to_string_lossy().replace('\\', "/");
                found.push((relative, fs::read(&path).expect("readable")));
            }
        }
    }
    found.sort();
    found
}

/// Behaviour: a region folder packs as all its files with `/` paths in path order, and a city file that is no game save
/// gives no network cells; a missing folder, a name that leaves the regions folder and a folder over the region job
/// input cap are refused with the reason, and an unknown regions folder refuses everything.
#[test]
fn a_region_packs_its_files_and_bad_sources_are_refused() {
    let (_root, regions) = fixture();
    let mut host = RegionFolders::new(Some(regions.clone()));
    let snapshot = host.pack("Src").expect("the region packs");
    let packed: Vec<(&str, &[u8])> = snapshot.files.iter().map(|f| (f.path.as_str(), f.bytes.as_slice())).collect();
    assert_eq!(
        packed,
        [("City - a.sc4", &b"city"[..]), ("Sub/note.txt", b"n"), ("region.ini", b"[Regional Settings]")]
    );
    assert!(snapshot.cities.is_empty());
    let missing = host.pack("Gone").unwrap_err();
    assert!(missing.contains("does not exist"), "{missing}");
    assert!(host.pack("../Regions").unwrap_err().contains("is refused"));
    fs::create_dir_all(regions.join("Big")).expect("made");
    let huge = fs::File::create(regions.join("Big").join("huge.sc4")).expect("made");
    huge.set_len(av_mods::REGION_JOB_INPUT_BYTES as u64 + 1).expect("sparse");
    let big = host.pack("Big").unwrap_err();
    assert!(big.contains(&format!("{} byte region job input cap", av_mods::REGION_JOB_INPUT_BYTES)), "{big}");
    let unknown = RegionFolders::new(None).pack("Src").unwrap_err();
    assert!(unknown.contains(REGIONS_ENV), "{unknown}");
}

/// Behaviour: a job's files become the new folder `out`, exactly those files, next to the source; nothing else
/// appears in the regions folder and no staging is left behind.
#[test]
fn published_files_become_the_target_folder() {
    let (root, regions) = fixture();
    let mut host = RegionFolders::new(Some(regions.clone()));
    host.publish("Src Giant", vec![file("region.ini", b"ini"), file("Deep/City - g.sc4", b"giant")])
        .expect("published");
    assert_eq!(names(&regions), ["Src", "Src Giant"]);
    let written = tree(&regions.join("Src Giant"));
    assert_eq!(
        written,
        [("Deep/City - g.sc4".to_owned(), b"giant".to_vec()), ("region.ini".to_owned(), b"ini".to_vec())]
    );
    assert_eq!(names(&staging_of(root.path())), [] as [&str; 0], "no staging is left");
    assert_eq!(
        names(&root.path().join(crate::region_backup::BACKUPS_FOLDER)),
        [".staging"],
        "no backup for a new folder"
    );
}

/// Behaviour: files that would land outside `out` (a climb, an absolute path, an empty part), a target name that
/// leaves the regions folder and duplicate paths are refused before anything is written.
#[test]
fn files_that_leave_the_target_are_refused_and_nothing_is_written() {
    let (root, regions) = fixture();
    let before = tree(&regions);
    let mut host = RegionFolders::new(Some(regions.clone()));
    for files in [
        vec![file("../evil.sc4", b"x")],
        vec![file("/abs.sc4", b"x")],
        vec![file("a/../../evil", b"x")],
        vec![file("ok", b"x"), file("ok", b"y")],
    ] {
        let why = host.publish("Out", files.clone()).unwrap_err();
        assert!(why.contains("refused") || why.contains("twice"), "{files:?}: {why}");
    }
    assert!(host.publish("../Out", vec![file("a", b"x")]).unwrap_err().contains("is refused"));
    assert!(host.publish("Src/inner", vec![file("a", b"x")]).unwrap_err().contains("is refused"));
    assert_eq!(tree(&regions), before, "the regions folder is untouched");
    assert!(!root.path().join("evil.sc4").exists() && !root.path().join("evil").exists());
    assert_eq!(names(&staging_of(root.path())), [] as [&str; 0]);
}

/// Behaviour: publishing over an existing folder first copies it to `RegionBackups/<out>-<stamp>`, then replaces it:
/// the target holds only the new files and the backup the old ones.
#[test]
fn an_existing_target_is_backed_up_then_replaced() {
    let (root, regions) = fixture();
    let mut host = RegionFolders::new(Some(regions.clone()));
    host.publish("Src", vec![file("region.ini", b"new")]).expect("published over the source");
    assert_eq!(tree(&regions.join("Src")), [("region.ini".to_owned(), b"new".to_vec())]);
    let backups = root.path().join(crate::region_backup::BACKUPS_FOLDER);
    let made: Vec<String> = names(&backups).into_iter().filter(|n| n != ".staging").collect();
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(made[0].starts_with("Src-"), "{made:?}");
    assert_eq!(
        tree(&backups.join(&made[0])),
        [
            ("City - a.sc4".to_owned(), b"city".to_vec()),
            ("Sub/note.txt".to_owned(), b"n".to_vec()),
            ("region.ini".to_owned(), b"[Regional Settings]".to_vec())
        ]
    );
    assert_eq!(names(&staging_of(root.path())), [] as [&str; 0]);
}

/// Behaviour: when the staged folder cannot be moved into place, the old folder is put back unchanged, the backup
/// stays, the error is the publish's answer and no staging is left behind.
#[test]
fn a_failed_swap_restores_the_old_folder() {
    let (root, regions) = fixture();
    let before = tree(&regions.join("Src"));
    let host = RegionFolders::new(Some(regions.clone()));
    let target = regions.join("Src");
    // The first move onto the target (the staged folder) fails; the move back of the old folder works.
    let mut failed_once = false;
    let mut rename = |from: &Path, to: &Path| -> io::Result<()> {
        if to == target && !failed_once {
            failed_once = true;
            return Err(io::Error::other("the disk went away"));
        }
        fs::rename(from, to)
    };
    let why = host.publish_with("Src", vec![file("region.ini", b"new")], &mut rename).unwrap_err();
    assert!(why.contains("the disk went away"), "{why}");
    assert_eq!(tree(&regions.join("Src")), before, "the old folder is back");
    let backups = root.path().join(crate::region_backup::BACKUPS_FOLDER);
    assert_eq!(names(&backups).iter().filter(|n| n.starts_with("Src-")).count(), 1, "the backup stays");
    assert_eq!(names(&staging_of(root.path())), [] as [&str; 0]);
}
