//! Enumerates the entries of an INI file in file order, matching section names case-insensitively, skipping comment and malformed lines, and handling CRLF line endings and long lines.
//! Also exercised after a section-existence check, since type registration calls enumeration after that check.
//! The expected entries are those enumeration produces for the same files.

use framework::ini::IniFile;
use std::path::PathBuf;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sc4_ini_enum_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Writes `data` as `name` in `d` and enumerates `section`: (ret, `["key=value"]`). With `reg` it
/// first asks `section_exists_in_file` and returns `None` when the section is not there.
fn enumerate(
    d: &std::path::Path,
    name: &str,
    contents: &[u8],
    section: &str,
    reg: bool,
) -> Option<(bool, Vec<String>)> {
    if !contents.is_empty() {
        std::fs::write(d.join(name), contents).unwrap();
    }
    let mut ini = IniFile::new();
    ini.set_path(d.join(name).to_str().unwrap());
    if reg && !ini.section_exists_in_file(section) {
        return None;
    }
    let mut got = Vec::new();
    let r = ini.enum_entries(section, |k, v| got.push(format!("{k}={v}")));
    Some((r, got))
}

fn v(a: &[&str]) -> Vec<String> {
    a.iter().map(std::string::ToString::to_string).collect()
}

/// File order (not sorted), a repeated key, ';' comment skipped, '#' line kept as a key, blanks
/// around key and value trimmed, lines without '=', with empty value or empty key skipped,
/// value with '=', blank-only line; the walk ends at the next header. Section match ignores case.
#[test]
fn entries_in_file_order() {
    let d = dir("order");
    let data: &[u8] = b"[Other]\nx=1\n[ExemplarCategories]\nZeta=0x1,0x2\nAlpha = 3 , 4 \n; c=1\n#h=2\n\t Key\t=\tval\t\nnoequals\nempty=\n=novalue\nZeta=dup\nq=a=b\n \t \nlast=1\n[Next]\nn=1\n";
    let want = v(&["Zeta=0x1,0x2", "Alpha=3 , 4", "#h=2", "Key=val", "Zeta=dup", "q=a=b", "last=1"]);
    for section in ["ExemplarCategories", "exemplarcategories", "EXEMPLARCATEGORIES"] {
        for reg in [false, true] {
            assert_eq!(enumerate(&d, "a.ini", data, section, reg), Some((true, want.clone())), "{section} {reg}");
        }
    }
    assert_eq!(enumerate(&d, "a.ini", b"", "Next", true), Some((true, v(&["n=1"]))));
    assert_eq!(enumerate(&d, "a.ini", b"", "Missing", false), Some((false, vec![])));
    assert_eq!(enumerate(&d, "a.ini", b"", "Missing", true), None);
    assert_eq!(enumerate(&d, "missing.ini", b"", "ExemplarCategories", false), Some((false, vec![])));
    let _ = std::fs::remove_dir_all(&d);
}

/// CRLF endings, blank lines, lines longer than the original's 40-byte read chunks, no newline at
/// the end of the file, and a key line ending exactly at a chunk boundary.
#[test]
fn crlf_long_lines_and_chunk_boundaries() {
    let d = dir("chunks");
    let b: &[u8] = b"\r\n\r\n[S]\r\n\r\nlong_key_name_that_goes_past_forty_bytes_of_chunk = a value that is also much longer than forty bytes\r\n\r\r\n\nk2=v2\r\nk3 = v3";
    let want = v(&[
        "long_key_name_that_goes_past_forty_bytes_of_chunk=a value that is also much longer than forty bytes",
        "k2=v2",
        "k3=v3",
    ]);
    assert_eq!(enumerate(&d, "b.ini", b, "s", false), Some((true, want)));
    let g: &[u8] = b"[0123456789012345678901234567890123456]\nabcdefghijklmnopqrstuvwxyz0123456789=ab\ncd=ef\n";
    let sec = "0123456789012345678901234567890123456";
    assert_eq!(
        enumerate(&d, "g.ini", g, sec, true),
        Some((true, v(&["abcdefghijklmnopqrstuvwxyz0123456789=ab", "cd=ef"])))
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Duplicate section (the first one is used and "[]" ends it), header with leading blanks and a
/// trailing comment, "[x" is not a header, section names keep inner blanks, a section at the end
/// of the file has no entries, an empty file has no sections.
#[test]
fn section_header_rules() {
    let d = dir("headers");
    let c: &[u8] = b"  [Dup] ; first\na=1\n[]\nb=2\n[Dup]\nc=3\n";
    assert_eq!(enumerate(&d, "c.ini", c, "dup", false), Some((true, v(&["a=1"]))));
    assert_eq!(enumerate(&d, "c.ini", b"", "Dup", true), Some((true, v(&["a=1"]))));
    let dd: &[u8] = b"[T]\na=1\n[x\nb=2\n";
    assert_eq!(enumerate(&d, "d.ini", dd, "t", true), Some((true, v(&["a=1"]))));
    assert_eq!(enumerate(&d, "d.ini", b"", "x", false), Some((false, vec![])));
    assert_eq!(enumerate(&d, "d.ini", b"", "", false), Some((false, vec![])));
    let e: &[u8] = b"[ Sp ]\nk=v\n[End]";
    assert_eq!(enumerate(&d, "e.ini", e, " sp ", true), Some((true, v(&["k=v"]))));
    assert_eq!(enumerate(&d, "e.ini", b"", "sp", false), Some((false, vec![])));
    assert_eq!(enumerate(&d, "e.ini", b"", "end", true), Some((true, vec![])));
    std::fs::write(d.join("f.ini"), b"").unwrap();
    assert_eq!(enumerate(&d, "f.ini", b"", "any", false), Some((false, vec![])));
    let _ = std::fs::remove_dir_all(&d);
}
