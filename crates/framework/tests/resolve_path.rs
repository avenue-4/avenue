//! Verifies that `resolve_path` and `fullpath_in` return the expected results for the same path/base pairs.

use framework::file::{fullpath_in, resolve_path};
use framework::string::EngineString;
use std::fmt::Write as _;

/// "PATH|BASE" (BASE "~": no base pointer).
fn cases() -> Vec<String> {
    let mut v: Vec<String> = [
        "/abs/file|/base",
        "/abs/./x|/base",
        "/abs/../x|/base",
        "City - X.sc4|/Users/me/Cities/Reg",
        "City - X.sc4|/Users/me/Cities/Reg/",
        "a/../b|/u/v",
        "../b|/u",
        "../b|/u/v",
        "../../b|/u/v",
        "./x|/u",
        "x/.|/u",
        "x/|/u",
        "|/u",
        "|",
        "rel|",
        "rel|~",
        "/abs|~",
        "/|~",
        "..|",
        "a/..|",
        "a/b/..|",
        "a//b|/u",
        "x/./y/../z/|/r/s/t",
        "....|/u",
        "x/...|/u",
        ".hidden|/u",
        "b|/",
        "a/b/../../..|/u",
        "a/b/../../c|/u/v",
        "a/.././b/|/u/v/",
        "./|/u",
        "../|/u/v",
        "x|rel/base",
        "x|.",
        "x|..",
        "x|./",
        "x|a/..",
        "x|//",
        "/./x|~",
        "a|b",
    ]
    .iter()
    .map(std::string::ToString::to_string)
    .collect();
    let a = |n: usize| "a".repeat(n);
    // Base length limit (512 copies, 513 fails) and the joined limit (512, and the 512-byte
    // destination of the EngineString overload needs fewer than 512).
    v.push(format!("x|/{}", a(511)));
    v.push(format!("x|/{}", a(512)));
    v.push(format!("{}|/b", a(509)));
    v.push(format!("{}|/b", a(508)));
    v.push(format!("{}|/b", a(507)));
    v.push(format!("{}/|/b", a(507)));
    v.push(format!("{}|/b", a(510)));
    v
}

fn port_output(cases: &[String]) -> String {
    let mut out = String::new();
    for (k, c) in cases.iter().enumerate() {
        let i = k + 1;
        let (path, base) = c.split_once('|').unwrap();
        let mut o = EngineString::from_str("<init>");
        let b = (base != "~").then(|| EngineString::from_str(base));
        let r = resolve_path(&mut o, &EngineString::from_str(path), b.as_ref());
        let _ = writeln!(out, "rp{i} {} [{}]", u8::from(r), o.as_str());
        let cb = if base == "~" { "" } else { base };
        match fullpath_in(path.as_bytes(), None, cb.as_bytes()) {
            Some(m) => {
                let _ = writeln!(out, "fp{i} [{}]", String::from_utf8_lossy(&m));
            }
            None => {
                let _ = writeln!(out, "fp{i} NULL");
            }
        }
        match fullpath_in(path.as_bytes(), Some(8), cb.as_bytes()) {
            Some(m) => {
                let _ = writeln!(out, "fs{i} 1 [{}]", String::from_utf8_lossy(&m));
            }
            None => {
                let _ = writeln!(out, "fs{i} NULL");
            }
        }
    }
    out
}

/// The first cases: absolute paths ignore the base, relative ones join it, `.` / `..` segments
/// are collapsed (`..` above the root fails), a trailing slash stays, and the `Fullpath(char*, ..)`
/// form with an 8-byte buffer (`fs`) fails when the result does not fit. Lines are
/// `rp` (`ResolvePath`: flag and string, "<init>" when it fails), `fp` (unbounded Fullpath) and `fs`.
#[test]
fn resolve_path_matches_the_original_on_common_paths() {
    let out = port_output(&cases());
    let expected = [
        "rp1 1 [/abs/file]",
        "fp1 [/base//abs/file]",
        "fs1 NULL",
        "rp2 1 [/base//abs/x]",
        "fp2 [/base//abs/x]",
        "fs2 NULL",
        "rp3 1 [/base//x]",
        "fp3 [/base//x]",
        "fs3 NULL",
        "rp4 1 [/Users/me/Cities/Reg/City - X.sc4]",
        "fp4 [/Users/me/Cities/Reg/City - X.sc4]",
        "fs4 NULL",
        "rp5 1 [/Users/me/Cities/Reg/City - X.sc4]",
        "fp5 [/Users/me/Cities/Reg/City - X.sc4]",
        "fs5 NULL",
        "rp6 1 [/u/v/b]",
        "fp6 [/u/v/b]",
        "fs6 1 [/u/v/b]",
        "rp7 0 [<init>]",
        "fp7 NULL",
        "fs7 NULL",
        "rp8 1 [/u/b]",
        "fp8 [/u/b]",
        "fs8 1 [/u/b]",
        "rp9 0 [<init>]",
        "fp9 NULL",
        "fs9 NULL",
        "rp10 1 [/u/x]",
        "fp10 [/u/x]",
        "fs10 1 [/u/x]",
        "rp11 1 [/u/x]",
        "fp11 [/u/x]",
        "fs11 1 [/u/x]",
        "rp12 1 [/u/x/]",
        "fp12 [/u/x/]",
        "fs12 1 [/u/x/]",
        "rp13 1 [/u/]",
        "fp13 [/u/]",
        "fs13 1 [/u/]",
        "rp14 1 [/]",
        "fp14 [/]",
        "fs14 1 [/]",
    ];
    assert_eq!(out.lines().take(42).collect::<Vec<_>>(), expected);
}

/// The 512-byte limits (cases 41..47, strings of 'a' around the limit): per case the `ResolvePath`
/// flag, its result length and the Fullpath result length (`None` = NULL), as the original gave.
#[test]
fn resolve_path_matches_the_original_at_the_length_limits() {
    let out = port_output(&cases());
    let lines: Vec<&str> = out.lines().collect();
    let len_of = |l: &str| l.split_once('[').map(|(_, r)| r.trim_end_matches(']').len());
    let got: Vec<(char, usize, Option<usize>)> = (41..=47)
        .map(|n| {
            let rp = lines[3 * (n - 1)];
            (rp.as_bytes()[rp.find(' ').unwrap() + 1] as char, len_of(rp).unwrap(), len_of(lines[3 * (n - 1) + 1]))
        })
        .collect();
    let want = [
        ('0', 6, None),
        ('0', 6, None),
        ('0', 6, Some(512)),
        ('1', 511, Some(511)),
        ('1', 510, Some(510)),
        ('1', 511, Some(511)),
        ('0', 6, None),
    ];
    assert_eq!(got, want);
}
