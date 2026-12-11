use super::*;

#[test]
fn splitpath_parts() {
    let (d, dir, f, e) = splitpath(b"/a/b.c/name.txt");
    assert!(d.is_empty());
    assert_eq!((dir.as_slice(), f.as_slice(), e.as_slice()), (&b"/a/b.c/"[..], &b"name"[..], &b".txt"[..]));
    // A dot only in the directory part is no extension.
    let (_, dir, f, e) = splitpath(b"/a.b/name");
    assert_eq!((dir.as_slice(), f.as_slice(), e.as_slice()), (&b"/a.b/"[..], &b"name"[..], &b""[..]));
    let (_, dir, f, e) = splitpath(b"plain");
    assert_eq!((dir.as_slice(), f.as_slice(), e.as_slice()), (&b""[..], &b"plain"[..], &b""[..]));
}

#[test]
fn split_directory_from_the_end() {
    let mut p = Vec::new();
    let mut n = 2;
    assert!(split_directory(b"/a/b", &mut p, &mut n));
    assert_eq!(n, 2);
    assert_eq!(p, vec![b"b/".to_vec(), b"/a/".to_vec()]);
    let mut n = 48;
    assert!(split_directory(b"/a/b/c/", &mut p, &mut n));
    assert_eq!(n, 3);
    assert_eq!(p, vec![b"c/".to_vec(), b"b/".to_vec(), b"a/".to_vec()]);
    let mut n = 2;
    assert!(split_directory(b"/", &mut p, &mut n));
    assert_eq!(n, 0);
    let mut n = 2;
    assert!(!split_directory(b"", &mut p, &mut n));
    assert_eq!(n, 0);
    let mut n = 2;
    assert!(split_directory(b"/x/", &mut p, &mut n));
    assert_eq!(n, 1);
    assert_eq!(p, vec![b"x/".to_vec()]);
}

#[test]
fn wildcards() {
    assert!(wildcard_match("City.SC4", "*.sc4", false));
    assert!(!wildcard_match("City.SC4", "*.sc4", true));
    assert!(wildcard_match("abc", "a?c", true));
    assert!(wildcard_match("abc", "*", true));
    assert!(wildcard_match("", "", true));
    assert!(!wildcard_match("ab", "abc", true));
    assert!(wildcard_match("a.b.c", "*.c", true));
}

/// Entries are classified with `stat`, not `lstat`, so a symlink to a directory counts as a directory.
/// If `stat` fails, the listing ends there, so a lone dangling symlink yields nothing.
#[test]
#[cfg(unix)] // Unix symlinks.
fn std_entries_follow_symlinks_and_stop_at_a_failed_stat() {
    let root = std::env::temp_dir().join(format!("sc4-fb-fs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let linked = root.join("linked");
    std::fs::create_dir_all(linked.join("real")).unwrap();
    std::os::unix::fs::symlink(linked.join("real"), linked.join("link")).unwrap();
    let fs = StdFileSystem;
    let p = format!("{}/", linked.display());
    let mut dirs = fs.read_entries(&p, true);
    dirs.sort();
    assert_eq!(dirs, ["link", "real"]);
    assert!(fs.read_entries(&p, false).is_empty());
    let dangling = root.join("dangling");
    std::fs::create_dir_all(&dangling).unwrap();
    std::os::unix::fs::symlink(root.join("nowhere"), dangling.join("gone")).unwrap();
    let p = format!("{}/", dangling.display());
    assert!(fs.read_entries(&p, false).is_empty());
    assert!(fs.read_entries(&p, true).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn extensions() {
    assert_eq!(get_path_extension("x/y.Png"), ".Png");
    assert_eq!(get_path_extension("x.y/z"), "");
    assert_eq!(file_name_and_extension("/a/b/c.d"), "c.d");
}
