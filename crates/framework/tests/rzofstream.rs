//! Constructor stores the count, byte-swap, binary and flush-after-every-write settings, then opens the file in truncate or append mode.
//! If the file does not open, the fail bit is set.
//! Tests should cover the bytes that reach the file, the path setter, error reporting, flush, and drop behaviour.

use framework::stream::{OutputFileStream, get_true_name};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// (file, binary, swap, `flush_each`, append, pre-existing content). The last one cannot open.
type Case = (&'static str, bool, bool, bool, bool, Option<&'static str>);

const CASES: [Case; 5] = [
    ("trunc_bin", true, false, false, false, Some("OLD")),
    ("app_text", false, true, true, true, Some("OLD")),
    ("app_new", true, false, true, true, None),
    ("trunc_new", false, true, false, false, None),
    ("missing/x", true, false, false, false, None),
];

const WRITES: [&str; 2] = ["abc", "defg"];

fn dir(side: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc4-rzofstream-{}", std::process::id())).join(side);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for (f, .., pre) in CASES {
        if let Some(p) = pre {
            std::fs::write(d.join(f), p).unwrap();
        }
    }
    d
}

fn contents(d: &Path) -> String {
    let mut out = String::new();
    for (i, (f, ..)) in CASES.iter().enumerate() {
        let c = std::fs::read(d.join(f)).map(|b| String::from_utf8_lossy(&b).into_owned());
        let _ = writeln!(out, "file{i} {}", c.unwrap_or_else(|_| "<none>".into()));
    }
    out
}

fn port_output(d: &std::path::Path) -> String {
    let mut out = String::new();
    for (i, &(f, bin, swap, fe, app, _)) in CASES.iter().enumerate() {
        let path = d.join(f);
        let s = OutputFileStream::new(path.to_str().unwrap(), bin, swap, fe, app, &|| {
            unreachable!("the name has a separator")
        });
        let _ = writeln!(out, "cnt{i} {}", s.ref_count.get());
        let _ = writeln!(out, "swap{i} {}", u8::from(s.swap));
        let _ = writeln!(out, "ud{i} 0x0");
        let _ = writeln!(out, "flags{i} {} {}", u8::from(s.binary), u8::from(s.flush_each));
        let _ = writeln!(out, "err{i} {}", u8::from(s.get_error()));
        for (k, w) in WRITES.iter().enumerate() {
            let _ = writeln!(out, "set{i}_{k} {}", u8::from(s.set_rz_char_str(w.as_bytes())));
        }
        s.flush();
        let _ = writeln!(out, "err{i}b {}", u8::from(s.get_error()));
        drop(s);
    }
    out + &contents(d)
}

/// What the original's constructor, `SetCharStr`, `GetError` and the file contents give for
/// each of [`CASES`] (one line per field).
const EXPECTED: &str = "\
cnt0 0\n\
swap0 0\n\
ud0 0x0\n\
flags0 1 0\n\
err0 0\n\
set0_0 1\n\
set0_1 1\n\
err0b 0\n\
cnt1 0\n\
swap1 1\n\
ud1 0x0\n\
flags1 0 1\n\
err1 0\n\
set1_0 1\n\
set1_1 1\n\
err1b 0\n\
cnt2 0\n\
swap2 0\n\
ud2 0x0\n\
flags2 1 1\n\
err2 0\n\
set2_0 1\n\
set2_1 1\n\
err2b 0\n\
cnt3 0\n\
swap3 1\n\
ud3 0x0\n\
flags3 0 0\n\
err3 0\n\
set3_0 1\n\
set3_1 1\n\
err3b 0\n\
cnt4 0\n\
swap4 0\n\
ud4 0x0\n\
flags4 1 0\n\
err4 1\n\
set4_0 0\n\
set4_1 0\n\
err4b 1\n\
file0 abcdefg\n\
file1 OLDabcdefg\n\
file2 abcdefg\n\
file3 abcdefg\n\
file4 <none>\n";

#[test]
fn rzofstream_stores_its_flags_and_writes_the_bytes() {
    assert_eq!(port_output(&dir("port")), EXPECTED);
}

/// A name without a separator is placed in the folder that holds the `.app` bundle (the directory of the bundle path); a name containing '/' is kept as given.
#[test]
fn true_name_goes_next_to_the_bundle() {
    let app = || "/Games/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app".to_string();
    assert_eq!(get_true_name("Query.txt", &app), "/Games/SimCity 4 Deluxe/Query.txt");
    assert_eq!(get_true_name("/tmp/Query.txt", &|| unreachable!()), "/tmp/Query.txt");
    assert_eq!(get_true_name("a/b", &|| unreachable!()), "a/b");
}

/// On Windows a name containing '\' is a path too and is kept as given, and the bundle's folder
/// ends at its last '\' (the Windows game's file calls take both separators). On the Mac and
/// Linux '\' is a name byte, so the name goes next to the bundle.
#[test]
fn true_name_treats_a_backslash_as_a_separator_only_on_windows() {
    if cfg!(windows) {
        assert_eq!(get_true_name("C:\\Temp\\Query.txt", &|| unreachable!()), "C:\\Temp\\Query.txt");
        let app = || "C:\\Games\\SimCity 4\\SimCity 4.exe".to_string();
        assert_eq!(get_true_name("Query.txt", &app), "C:\\Games\\SimCity 4\\Query.txt");
    } else {
        let app = || "/Games/SC4.app".to_string();
        assert_eq!(get_true_name("a\\Query.txt", &app), "/Games/a\\Query.txt");
    }
}
