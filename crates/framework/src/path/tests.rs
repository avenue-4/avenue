use super::*;

#[test]
fn test_rz_path_split() {
    let p = Path::from_path("/usr/local/share/test.dat");
    assert_eq!(p.directory(), "/usr/local/share/");
    assert_eq!(p.filename(), "test");
    assert_eq!(p.extension(), ".dat");
    assert_eq!(p.full_path(), "/usr/local/share/test.dat");
}

#[test]
fn test_rz_path_no_extension() {
    let p = Path::from_path("/tmp/myfile");
    assert_eq!(p.directory(), "/tmp/");
    assert_eq!(p.filename(), "myfile");
    assert_eq!(p.extension(), "");
}

#[test]
fn test_rz_path_just_filename() {
    let p = Path::from_path("file.txt");
    assert_eq!(p.filename(), "file");
    assert_eq!(p.extension(), ".txt");
}

#[test]
fn test_rz_path_empty() {
    let p = Path::from_path("");
    assert_eq!(p.full_path(), "");
}

/// A trailing '/' leaves everything in the directory part; the last '.' only counts as an extension separator when it comes after the last '/'.
#[test]
fn test_rz_path_trailing_slash_and_dots() {
    let p = Path::from_path("/Users/x/Web Pages/fam/FamilyGFX/");
    assert_eq!(p.directory(), "/Users/x/Web Pages/fam/FamilyGFX/");
    assert_eq!((p.filename(), p.extension()), ("", ""));
    let p = Path::from_path("/a.b/c");
    assert_eq!((p.directory(), p.filename(), p.extension()), ("/a.b/", "c", ""));
    let p = Path::from_path("/a/.rc");
    assert_eq!((p.filename(), p.extension()), ("", ".rc"));
    let p = Path::from_path("x.tar.gz");
    assert_eq!((p.directory(), p.filename(), p.extension()), ("", "x.tar", ".gz"));
}

/// Behaviour: '\' separates folders on Windows only; on the Mac and Linux it is part of the name.
/// Why: the Mac game splits at '/' alone, and the Windows game's file calls take both.
#[test]
fn a_backslash_splits_the_path_only_on_windows() {
    let p = Path::from_path("a\\b\\c.txt");
    let expected = if cfg!(windows) { ("a\\b\\", "c") } else { ("", "a\\b\\c") };
    assert_eq!((p.directory(), p.filename()), expected);
    assert_eq!(p.extension(), ".txt");
}

#[test]
fn test_fix_directory_string() {
    assert_eq!(Path::fix_directory_string("/foo"), "/foo/");
    assert_eq!(Path::fix_directory_string("/foo/"), "/foo/");
    // Only a leading '/' counts as a root, and an empty string stays empty.
    assert_eq!(Path::fix_directory_string("./rel"), "/./rel/");
    assert_eq!(Path::fix_directory_string(""), "");
}

#[test]
fn test_fix_extension_string() {
    assert_eq!(Path::fix_extension_string("dat"), ".dat");
    assert_eq!(Path::fix_extension_string(".dat"), ".dat");
    assert_eq!(Path::fix_extension_string(""), "");
}

/// Covers a plain assignment, the early return when the name is unchanged, and the split branch that keeps only the name part of a full path.
#[test]
fn test_set_filename_branches() {
    let mut p = Path::from_path("/d/old.txt");
    assert!(p.set_filename("new.name", false));
    assert_eq!(p.filename(), "new.name");
    assert!(p.set_filename("new.name", true));
    assert_eq!(p.filename(), "new.name");
    assert!(p.set_filename("/x/y/face.bmp", true));
    assert_eq!(p.filename(), "face");
    assert!(p.set_filename("/x/y/", true));
    assert_eq!(p.filename(), "");
    assert_eq!((p.directory(), p.extension()), ("/d/", ".txt"));
}

/// Covers a plain assignment, which gets a leading '.', the split branch that keeps only the extension part (without the fix applied), and the early return when the extension is unchanged.
#[test]
fn test_set_extension_branches() {
    let mut p = Path::from_path("/d/name");
    assert!(p.set_extension("bmp", false));
    assert_eq!(p.extension(), ".bmp");
    assert!(p.set_extension("/x/face.jpg", true));
    assert_eq!(p.extension(), ".jpg");
    // Splitpath of a name without a dot gives an empty extension, not ".jpg".
    assert!(p.set_extension("jpg", true));
    assert_eq!(p.extension(), "");
    assert!(p.set_extension("", true));
    assert_eq!(p.extension(), "");
    assert_eq!(p.full_path(), "/d/name");
    // The stored extension is fixed first, then compared.
    p.extension = "dat".into();
    assert!(p.set_extension(".dat", true));
    assert_eq!(p.extension(), ".dat");
}
