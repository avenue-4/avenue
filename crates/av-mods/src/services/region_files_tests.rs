//! The region-files sandbox on a real folder: files go round, a swap is whole or not at all, and every way out of
//! the roots is refused.

use super::*;

struct Fixture {
    _dir: tempfile::TempDir,
    region: PathBuf,
    // Read only by the Unix tests (a locked folder, a symlink swap).
    #[cfg_attr(not(unix), allow(dead_code))]
    staging: PathBuf,
    service: RegionFileService,
}

fn fixture(cap: u64) -> Fixture {
    let dir = tempfile::tempdir().expect("a temp folder");
    let region = dir.path().join("Regions").join("Timbuktu");
    let staging = dir.path().join("staging").join("sample_dir");
    fs::create_dir_all(&region).expect("the region folder");
    let service = RegionFileService::new(&region, &staging, cap).expect("the service");
    Fixture { _dir: dir, region, staging, service }
}

fn names(entries: &[FileEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

/// Behaviour: a file written is read back and listed with its size; a rename and a remove act inside the root; a
/// prepared folder swapped in replaces every region file, and the backup the swap took restores the old ones; a
/// failing swap leaves the old region in place.
#[test]
fn region_files_round_trip_and_atomic_swap() {
    let f = fixture(REGION_FILE_BYTES);
    let s = &f.service;
    s.write(RegionRoot::Region, "City - A.sc4", b"old city").expect("written");
    s.write(RegionRoot::Region, "config.bmp", b"old map").expect("written");
    assert_eq!(s.read(RegionRoot::Region, "City - A.sc4").expect("read"), b"old city");
    let listed = s.list(RegionRoot::Region, "").expect("listed");
    assert_eq!(names(&listed), vec!["City - A.sc4", "config.bmp"]);
    assert_eq!(listed[0], FileEntry { name: "City - A.sc4".to_owned(), is_dir: false, bytes: 8 });

    s.write(RegionRoot::Staging, "next/City - B.sc4", b"new city").expect("written");
    s.write(RegionRoot::Staging, "next/maps/config.bmp", b"new map").expect("written");
    s.rename(RegionRoot::Staging, "next/City - B.sc4", "next/City - C.sc4").expect("renamed");
    s.write(RegionRoot::Staging, "next/stale.txt", b"x").expect("written");
    s.remove(RegionRoot::Staging, "next/stale.txt").expect("removed");
    assert_eq!(names(&s.list(RegionRoot::Staging, "next").expect("listed")), vec!["City - C.sc4", "maps"]);

    let backup = s.commit_swap("next").expect("swapped");
    assert_eq!(names(&s.list(RegionRoot::Region, "").expect("listed")), vec!["City - C.sc4", "maps"]);
    assert_eq!(s.read(RegionRoot::Region, "maps/config.bmp").expect("read"), b"new map");
    assert!(s.list(RegionRoot::Staging, "").expect("listed").iter().all(|entry| entry.name != BACKUPS));

    s.restore(backup).expect("restored");
    assert_eq!(names(&s.list(RegionRoot::Region, "").expect("listed")), vec!["City - A.sc4", "config.bmp"]);
    assert_eq!(s.read(RegionRoot::Region, "config.bmp").expect("read"), b"old map");
    assert_eq!(s.backup().expect("a second backup"), BackupId(backup.0 + 1));
    assert!(matches!(s.restore(BackupId(99)), Err(RegionFileError::NoBackup(BackupId(99)))));

    // A move that fails halfway: the prepared folder cannot give its entries away.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        s.write(RegionRoot::Staging, "locked/City - D.sc4", b"never").expect("written");
        let locked = f.staging.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("locked");
        let failed = s.commit_swap("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlocked");
        assert!(matches!(failed, Err(RegionFileError::Io(_))), "{failed:?}");
        assert_eq!(names(&s.list(RegionRoot::Region, "").expect("listed")), vec!["City - A.sc4", "config.bmp"]);
        assert_eq!(fs::read(f.region.join("City - A.sc4")).expect("read"), b"old city");
    }
}

/// Behaviour: absolute paths, `..`, NUL bytes, backslashes, colons, reserved device names and trailing dots are
/// refused; so are symbolic links (in the middle of a path, at its end, inside a folder about to be swapped, or as a
/// root) and reads or writes over the byte cap; a listing leaves links out.
#[test]
fn region_files_refuses_traversal_and_symlinks() {
    let f = fixture(16);
    let s = &f.service;
    for path in [
        "/etc/passwd",
        "../outside.sc4",
        "maps/../../outside",
        "./City.sc4",
        "",
        "a//b",
        "City\0.sc4",
        "maps\\..\\x",
        "C:/Windows",
        "City.sc4:stream",
        "CON",
        "nul.txt",
        "Com1.sc4",
        "lpt9",
        "trailing.",
        "trailing ",
    ] {
        assert!(
            matches!(s.write(RegionRoot::Region, path, b"x"), Err(RegionFileError::BadPath { .. })),
            "{path:?} is refused"
        );
        assert!(check_relative(path).is_err(), "{path:?}");
    }
    for path in ["../outside.sc4", "maps/../../outside", "./City.sc4"] {
        assert!(
            matches!(check_relative(path), Err(RegionFileError::BadPath { why: "it has a relative component", .. })),
            "{path:?} names its relative component"
        );
    }
    assert!(check_relative("com0.sc4").is_ok() && check_relative("console.txt").is_ok());
    assert!(check_relative("maps/City - A.sc4").is_ok());

    assert!(matches!(
        s.write(RegionRoot::Region, "big", &[0; 17]),
        Err(RegionFileError::TooLarge { bytes: 17, cap: 16 })
    ));
    // A file over the cap is refused before it is read, with its whole size.
    fs::write(f.region.join("big"), [0u8; 1000]).expect("a big file");
    assert!(matches!(s.read(RegionRoot::Region, "big"), Err(RegionFileError::TooLarge { bytes: 1000, cap: 16 })));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = f._dir.path().join("outside");
        fs::create_dir_all(&outside).expect("a folder outside");
        fs::write(outside.join("secret"), b"secret").expect("a file outside");
        symlink(&outside, f.region.join("linked")).expect("a folder link");
        symlink(outside.join("secret"), f.region.join("secret.sc4")).expect("a file link");
        for path in ["linked/secret", "secret.sc4"] {
            assert!(matches!(s.read(RegionRoot::Region, path), Err(RegionFileError::Symlink { .. })), "{path}");
        }
        assert!(matches!(s.write(RegionRoot::Region, "linked/new", b"x"), Err(RegionFileError::Symlink { .. })));
        assert!(matches!(s.write(RegionRoot::Region, "secret.sc4", b"x"), Err(RegionFileError::Symlink { .. })));
        assert!(matches!(s.remove(RegionRoot::Region, "secret.sc4"), Err(RegionFileError::Symlink { .. })));
        assert_eq!(fs::read(outside.join("secret")).expect("read"), b"secret", "nothing outside changed");
        assert!(!outside.join("new").exists());
        assert_eq!(names(&s.list(RegionRoot::Region, "").expect("listed")), vec!["big"]);
        // The last component opened without following, past the path check.
        let opened = open_no_follow(&f.region.join("secret.sc4"), OpenOptions::new().read(true));
        assert!(matches!(opened, Err(RegionFileError::Symlink { .. })));

        s.write(RegionRoot::Staging, "next/ok.sc4", b"ok").expect("written");
        symlink(outside.join("secret"), f.staging.join("next").join("evil.sc4")).expect("a link to swap in");
        assert!(matches!(s.commit_swap("next"), Err(RegionFileError::Symlink { .. })));
        assert!(f.region.join("big").exists(), "a refused swap moves nothing");
        assert!(matches!(s.commit_swap(".backups"), Err(RegionFileError::BadPath { .. })));

        let linked_root = f._dir.path().join("linked_region");
        symlink(&f.region, &linked_root).expect("a root link");
        assert!(matches!(RegionFileService::new(&linked_root, &f.staging, 16), Err(RegionFileError::BadRoot(_))));
    }
}
