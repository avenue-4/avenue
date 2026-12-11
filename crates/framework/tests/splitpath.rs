//! `framework::path::splitpath` splits a path into its parts: the directory keeps its trailing slash, the extension starts at the last dot of the last component (so `.hidden` is all extension and `a/b/c` has none), a backslash is an ordinary character on Unix and a separator on Windows, the drive is always empty, and every output is cut to 255 bytes. Each output may be left out (`None`).

use framework::EngineString;
use framework::path::splitpath;

/// (path, directory, name, extension) as the original returns them.
const CASES: &[(&str, &str, &str, &str)] = &[
    ("", "", "", ""),
    ("/", "/", "", ""),
    ("a", "", "a", ""),
    (".", "", "", "."),
    ("..", "", ".", "."),
    ("a.b", "", "a", ".b"),
    ("/a/b/c.d", "/a/b/", "c", ".d"),
    ("/a.b/c", "/a.b/", "c", ""),
    ("/a/.rc", "/a/", "", ".rc"),
    ("x.tar.gz", "", "x.tar", ".gz"),
    ("/Users/x/Web Pages/fam/FamilyGFX/", "/Users/x/Web Pages/fam/FamilyGFX/", "", ""),
    ("/a/b.", "/a/", "b", "."),
    ("a/b/c", "a/b/", "c", ""),
    (".hidden", "", "", ".hidden"),
    ("/x.y/z.w/", "/x.y/z.w/", "", ""),
    WINDOWS_PATH,
    ("a//b..c", "a//", "b.", ".c"),
    ("/Plugins/Lot Configurations/Foo_Bar.SC4Lot", "/Plugins/Lot Configurations/", "Foo_Bar", ".SC4Lot"),
];

/// A backslash path splits by the host's separators (`framework::file::is_path_separator`): the Mac game
/// (and the port on Unix) treats '\' as an ordinary character, so the whole path before the dot is the name;
/// on Windows '\' separates folders too, so the directory ends at the last backslash. The drive stays empty
/// on both.
#[cfg(not(windows))]
const WINDOWS_PATH: (&str, &str, &str, &str) = ("C:\\win\\path.txt", "", "C:\\win\\path", ".txt");
#[cfg(windows)]
const WINDOWS_PATH: (&str, &str, &str, &str) = ("C:\\win\\path.txt", "C:\\win\\", "path", ".txt");

fn split(path: &str) -> (String, String, String, String) {
    let p = EngineString::from_str(path);
    let (mut d, mut dir, mut n, mut e) = (
        EngineString::from_str("D?"),
        EngineString::from_str("R?"),
        EngineString::from_str("N?"),
        EngineString::from_str("E?"),
    );
    splitpath(&p, Some(&mut d), Some(&mut dir), Some(&mut n), Some(&mut e));
    assert_eq!(d.as_str(), "", "the drive is always empty ({path:?})");
    (d.as_str().to_string(), dir.as_str().to_string(), n.as_str().to_string(), e.as_str().to_string())
}

#[test]
fn splitpath_splits_directory_name_and_extension() {
    for &(path, dir, name, ext) in CASES {
        let (_, d, n, e) = split(path);
        assert_eq!((d.as_str(), n.as_str(), e.as_str()), (dir, name, ext), "{path:?}");
    }
}

#[test]
fn splitpath_with_only_some_outputs() {
    for &(path, dir, name, ext) in CASES {
        let p = EngineString::from_str(path);
        let (mut n, mut e) = (EngineString::from_str("N?"), EngineString::from_str("E?"));
        splitpath(&p, None, None, Some(&mut n), Some(&mut e));
        assert_eq!((n.as_str(), e.as_str()), (name, ext), "name+ext of {path:?}");
        let mut d = EngineString::from_str("R?");
        splitpath(&p, None, Some(&mut d), None, None);
        assert_eq!(d.as_str(), dir, "dir of {path:?}");
    }
}

#[test]
fn splitpath_cuts_every_output_to_255_bytes() {
    let (_, _, n, e) = split(&"a".repeat(300));
    assert_eq!((n.len(), e.as_str()), (255, ""));
    let (_, dir, n, e) = split(&format!("/d/{}.{}", "n".repeat(280), "e".repeat(270)));
    assert_eq!((dir.as_str(), n.len(), e.len()), ("/d/", 255, 255));
    let (_, dir, n, e) = split(&format!("/{}/f.g", "x".repeat(298)));
    assert_eq!((dir.len(), n.as_str(), e.as_str()), (255, "f", ".g"));
}
