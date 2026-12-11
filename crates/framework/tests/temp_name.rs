//! Builds a temporary file name of the form `<dir><prefix><time><ext>`. An empty prefix becomes `RZ_` and a null extension becomes `.tmp`.
//! While a file with the candidate name already exists, the time is decremented by one and the name is retried.
//! `%d` prints the low 32 bits of the time as a signed value.
//! If the directory is missing, it gives up after 10000 attempts and leaves the name unchanged.

use framework::EngineString;
use framework::file::{get_temp_directory, make_temp_file_name_at, make_temp_path_name_at};
use std::path::PathBuf;

fn dir(tag: &str) -> String {
    let d: PathBuf = std::env::temp_dir().join(format!("sc4_temp_name_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    format!("{}/", d.display())
}

/// Runs `MakeTempFileName` in `dir` with `taken` files already present; returns the result and the
/// name with `dir` stripped.
fn make(dir: &str, prefix: &str, ext: Option<&str>, now: u64, taken: &[&str]) -> (bool, String) {
    for t in taken {
        std::fs::write(format!("{dir}{t}"), b"").unwrap();
    }
    let mut name = EngineString::from_str(prefix);
    let e = ext.map(EngineString::from_str);
    let r = make_temp_file_name_at(now, &EngineString::from_str(dir), &mut name, e.as_ref());
    let out = name.as_str().to_string();
    if r {
        let _ = std::fs::remove_file(&out);
    }
    for t in taken {
        let _ = std::fs::remove_file(format!("{dir}{t}"));
    }
    (r, out.strip_prefix(dir).map_or(out.clone(), str::to_string))
}

#[test]
fn temp_file_name_is_prefix_time_extension() {
    let d = dir("fmt");
    assert_eq!(make(&d, "pfx", None, 123456, &[]), (true, "pfx123456.tmp".into()));
    assert_eq!(make(&d, "pfx", Some(".sc4"), 123456, &[]), (true, "pfx123456.sc4".into()));
    assert_eq!(make(&d, "", None, 42, &[]), (true, "RZ_42.tmp".into()));
}

#[test]
fn temp_file_name_counts_the_time_down_while_the_file_exists() {
    let d = dir("down");
    assert_eq!(make(&d, "pfx", None, 1000, &["pfx1000.tmp", "pfx999.tmp"]), (true, "pfx998.tmp".into()));
    // t = 0 wraps to -1; a 64-bit time prints its low 32 bits as signed.
    assert_eq!(make(&d, "w", None, 0, &["w0.tmp"]), (true, "w-1.tmp".into()));
    assert_eq!(make(&d, "w", None, 4_294_967_298, &[]), (true, "w2.tmp".into()));
    assert_eq!(make(&d, "w", None, 2_147_483_648, &[]), (true, "w-2147483648.tmp".into()));
}

#[test]
fn temp_file_name_in_a_missing_directory_fails_and_keeps_the_name() {
    let d = dir("missing");
    assert_eq!(make(&format!("{d}missing/"), "p", None, 7, &[]), (false, "p".into()));
}

#[test]
fn temp_path_name_lives_in_the_temp_directory() {
    let mut tmp = EngineString::new();
    get_temp_directory(&mut tmp);
    let tmp = tmp.as_str().to_string();
    let path = |ext: Option<&str>, taken: &[&str]| {
        for t in taken {
            std::fs::write(format!("{tmp}{t}"), b"").unwrap();
        }
        let mut name = EngineString::from_str("sc4orc_tn_");
        let e = ext.map(EngineString::from_str);
        let r = make_temp_path_name_at(77, &mut name, e.as_ref());
        let out = name.as_str().to_string();
        let _ = std::fs::remove_file(&out);
        for t in taken {
            let _ = std::fs::remove_file(format!("{tmp}{t}"));
        }
        (r, out.strip_prefix(tmp.as_str()).map(str::to_string))
    };
    assert_eq!(path(None, &[]), (true, Some("sc4orc_tn_77.tmp".into())));
    assert_eq!(path(Some(".dat"), &["sc4orc_tn_77.dat", "sc4orc_tn_76.dat"]), (true, Some("sc4orc_tn_75.dat".into())));
}
