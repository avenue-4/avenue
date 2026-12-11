//! An ini built over a file handle (opened first, left unopened, or with no file at all) enumerates its sections in map order (lowercased bytes) and then its entries. The expected values are taken from the reference output for the same files; the file handle is a stand-in ([`PathFile`]).

use framework::ini::{IniFile, IniFileSource};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The file handle as the ini uses it: `Open` opens the path for reading (fails when it does not), `SetPath` replaces the path, and `Exists` asks the disk.
struct PathFile {
    path: RefCell<String>,
    open: Cell<bool>,
}
impl IniFileSource for PathFile {
    fn open(&self, _access: i32, _create: i32, _share: i32) -> bool {
        let ok = std::fs::File::open(&*self.path.borrow()).is_ok();
        self.open.set(ok);
        ok
    }
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn close(&self) -> bool {
        self.open.set(false);
        true
    }
    fn exists(&self) -> bool {
        std::path::Path::new(&*self.path.borrow()).is_file()
    }
    fn set_path(&self, path: &str) {
        *self.path.borrow_mut() = path.to_string();
    }
    fn open_access(&self) -> i32 {
        1
    }
    fn contents(&self) -> Vec<u8> {
        std::fs::read(&*self.path.borrow()).unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Open,
    Closed,
    Null,
}

/// Result of two `enum_sections` calls (identical) and `enum_entries(section)`.
struct Listing {
    sections: Vec<String>,
    sections_ret: bool,
    entries: Vec<String>,
    entries_ret: bool,
}

/// Writes `data` (when given) as `name` in a temp directory and lists the ini built over it.
fn list(tag: &str, name: &str, file_bytes: Option<&[u8]>, mode: Mode, section: &str) -> Listing {
    let d = std::env::temp_dir().join(format!("sc4_ini_from_file_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    if let Some(file_bytes) = file_bytes {
        std::fs::write(d.join(name), file_bytes).unwrap();
    }
    let file: Option<Rc<dyn IniFileSource>> = if mode == Mode::Null {
        None
    } else {
        let f = PathFile { path: RefCell::new(d.join(name).to_str().unwrap().to_string()), open: Cell::new(false) };
        if mode == Mode::Open {
            // Open (access 1, create 2, share 1) fails for a missing file.
            f.open(1, 2, 1);
        }
        Some(Rc::new(f))
    };
    let ini = IniFile::from_igz_file(file);
    let (mut first, mut second) = (Vec::new(), Vec::new());
    let r1 = ini.enum_sections(|s, extra| first.push(format!("{s}|{extra}")));
    let r2 = ini.enum_sections(|s, extra| second.push(format!("{s}|{extra}")));
    assert_eq!((r1, &first), (r2, &second), "a second EnumSections gives the same list");
    let mut entries = Vec::new();
    let entries_ret = ini.enum_entries(section, |k, v| entries.push(format!("{k}={v}")));
    let _ = std::fs::remove_dir_all(&d);
    Listing {
        sections: first.iter().map(|s| s.trim_end_matches('|').to_string()).collect(),
        sections_ret: r1,
        entries,
        entries_ret,
    }
}

/// Sections come back in map order (lowercased bytes, not file order), a repeated name in
/// another case keeps the first header's spelling, '_' sorts before letters, UTF-8 names after
/// 'z', "[]" and "[x" are not sections, a header with leading blanks and text after ']' is one.
#[test]
fn sections_in_map_order() {
    let data: &[u8] = b"[Zeta]\nz=1\n[alpha]\na=1\n[ALPHA]\nA=2\n  [_u] tail\nu=1\n[B c]\nb=2\n[\xc3\xa9t\xc3\xa9]\ne=1\n[]\n[x\n[Mid]\nm=3\n";
    let l = list("order", "a.ini", Some(data), Mode::Open, "Alpha");
    assert!(l.sections_ret);
    assert_eq!(l.sections, ["_u", "alpha", "B c", "Mid", "Zeta", "\u{e9}t\u{e9}"]);
    assert!(l.entries_ret);
    assert_eq!(l.entries, ["a=1"]);
}

/// A file that was not opened, or a null FileInterface, lists nothing and every call returns false.
#[test]
fn closed_or_null_file_lists_nothing() {
    let data: &[u8] = b"[Zeta]\nz=1\n";
    for mode in [Mode::Closed, Mode::Null] {
        let l = list("closed", "a.ini", Some(data), mode, "zeta");
        assert!(!l.sections_ret && l.sections.is_empty());
        assert!(!l.entries_ret && l.entries.is_empty());
    }
}

/// CRLF endings, no newline at the end and a header longer than the 40-byte read chunk.
#[test]
fn crlf_and_long_header() {
    let data: &[u8] = b"\r\n[One]\r\nk=v\r\n[A_header_name_that_is_longer_than_forty_bytes]\r\nq = r";
    let l = list("crlf", "b.ini", Some(data), Mode::Open, "a_header_name_that_is_longer_than_forty_bytes");
    assert!(l.sections_ret);
    assert_eq!(l.sections, ["A_header_name_that_is_longer_than_forty_bytes", "One"]);
    assert!(l.entries_ret);
    assert_eq!(l.entries, ["q=r"]);
}

/// No sections (key lines and commented headers), an empty file and a missing file: sections
/// succeed with an empty list for a readable file, fail for a missing one; entries always fail.
#[test]
fn no_sections() {
    let l = list("nosec", "c.ini", Some(b"k=v\n; [no]\n"), Mode::Open, "k");
    assert!(l.sections_ret && l.sections.is_empty() && !l.entries_ret);
    let l = list("empty", "d.ini", Some(b""), Mode::Open, "x");
    assert!(l.sections_ret && l.sections.is_empty() && !l.entries_ret);
    let l = list("missing", "missing.ini", None, Mode::Open, "x");
    assert!(!l.sections_ret && l.sections.is_empty() && !l.entries_ret);
}
