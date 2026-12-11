//! The section reads (`enum_entries`, `section_exists_in_file`, `enum_sections`) build the
//! file's section map once and reuse it, as IniFile builds its map when it opens the file.
//! Reading every section of a large rules file (NAM's intersection rules) must cost one pass over
//! the file, not one pass per section.

use super::*;
use std::cell::{Cell, RefCell};

/// An in-memory file, like the DBPF record the rules readers get from the resource manager.
struct MemFile {
    data: RefCell<Vec<u8>>,
    open: Cell<bool>,
    reads: Cell<u32>,
}

impl MemFile {
    fn new(text: &str) -> Rc<MemFile> {
        Rc::new(MemFile { data: RefCell::new(text.as_bytes().to_vec()), open: Cell::new(false), reads: Cell::new(0) })
    }
}

impl IniFileSource for MemFile {
    fn open(&self, _access: i32, _create: i32, _share: i32) -> bool {
        self.open.set(true);
        true
    }
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn close(&self) -> bool {
        self.open.set(false);
        true
    }
    fn exists(&self) -> bool {
        true
    }
    fn set_path(&self, _path: &str) {}
    fn open_access(&self) -> i32 {
        1
    }
    fn contents(&self) -> Vec<u8> {
        self.reads.set(self.reads.get() + 1);
        self.data.borrow().clone()
    }
}

fn ini_on(file: &Rc<MemFile>) -> IniFile {
    IniFile::from_igz_file(Some(Rc::clone(file) as Rc<dyn IniFileSource>))
}

fn entries(ini: &IniFile, section: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    ini.enum_entries(section, |k, v| out.push((k.to_string(), v.to_string()))).then_some(out)
}

fn sections(ini: &IniFile) -> Vec<String> {
    let mut out = Vec::new();
    assert!(ini.enum_sections(|s, v| {
        assert_eq!(v, "");
        out.push(s.to_string());
    }));
    out
}

/// A unique scratch file for the disk tests.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("avenue_ini_file_map_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn section_map_is_built_once_across_section_reads() {
    let file = MemFile::new("[A]\nk=1\n[b]\nx = y\n[Ordering_1]\nq=2\n");
    let ini = ini_on(&file);
    let reads_after_open = file.reads.get();
    for _ in 0..50 {
        assert_eq!(entries(&ini, "a"), Some(vec![("k".into(), "1".into())]));
        assert_eq!(entries(&ini, "B"), Some(vec![("x".into(), "y".into())]));
        assert_eq!(entries(&ini, "missing"), None);
        assert!(ini.section_exists_in_file("ORDERING_1"));
        assert!(!ini.section_exists_in_file("nope"));
        assert_eq!(sections(&ini), ["A", "b", "Ordering_1"]);
    }
    assert_eq!(ini.map_builds.get(), 1);
    assert_eq!(file.reads.get() - reads_after_open, 1);
}

#[test]
fn enum_sections_callback_can_read_each_section() {
    // The highway intersection reader enumerates the sections and reads each one from the callback.
    let file = MemFile::new("[S1]\na=1\n[s2]\nb=2\n");
    let ini = ini_on(&file);
    let mut seen = Vec::new();
    assert!(ini.enum_sections(|s, _| seen.push((s.to_string(), entries(&ini, s).unwrap()))));
    assert_eq!(
        seen,
        [("S1".to_string(), vec![("a".into(), "1".into())]), ("s2".to_string(), vec![("b".into(), "2".into())])]
    );
    assert_eq!(ini.map_builds.get(), 1);
}

#[test]
fn a_write_drops_the_section_map() {
    let path = scratch("write.ini");
    std::fs::write(&path, "[First]\na=1\n").unwrap();
    let mut ini = IniFile::from_file(path.to_str().unwrap()).unwrap();
    assert_eq!(entries(&ini, "first"), Some(vec![("a".into(), "1".into())]));
    assert_eq!(entries(&ini, "Added"), None);
    assert!(ini.write_entry("Added", "key", "value"));
    ini.save().unwrap();
    assert_eq!(entries(&ini, "added"), Some(vec![("key".into(), "value".into())]));
    assert!(ini.section_exists_in_file("ADDED"));
    assert_eq!(sections(&ini), ["Added", "First"]);
    assert_eq!(ini.map_builds.get(), 2);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_new_path_or_reload_drops_the_section_map() {
    let one = scratch("one.ini");
    let two = scratch("two.ini");
    std::fs::write(&one, "[One]\na=1\n").unwrap();
    std::fs::write(&two, "[Two]\nb=2\n").unwrap();
    let mut ini = IniFile::from_file(one.to_str().unwrap()).unwrap();
    assert!(ini.section_exists_in_file("one"));
    ini.set_path(two.to_str().unwrap());
    assert!(!ini.section_exists_in_file("one"));
    assert_eq!(entries(&ini, "two"), Some(vec![("b".into(), "2".into())]));
    std::fs::write(&two, "[Three]\nc=3\n").unwrap();
    ini.load().unwrap();
    assert_eq!(sections(&ini), ["Three"]);
    let _ = std::fs::remove_file(&one);
    let _ = std::fs::remove_file(&two);
}

#[test]
fn a_file_that_does_not_read_is_not_cached() {
    let path = scratch("late.ini");
    let _ = std::fs::remove_file(&path);
    let mut ini = IniFile::new();
    ini.set_path(path.to_str().unwrap());
    assert!(!ini.section_exists_in_file("s"));
    assert!(!ini.enum_sections(|_, _| {}));
    std::fs::write(&path, "[S]\nk=v\n").unwrap();
    assert_eq!(entries(&ini, "s"), Some(vec![("k".into(), "v".into())]));
    assert_eq!(ini.map_builds.get(), 1);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn large_file_enumerates_every_section_with_one_map() {
    // 20,000 sections of 5 entries, with comments, blank lines, CRLF ends, a repeated section
    // header (the first one wins) and entries that are skipped (no '=', empty key or value).
    const SECTIONS: usize = 20_000;
    let mut text = String::from("; header comment\r\n\r\n");
    let mut expected: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for s in 0..SECTIONS {
        let name = format!("HighwayIntersectionInfo_0x{s:08X}");
        text.push_str(&format!("  [{name}]  ; trailing\r\n"));
        let mut pairs = Vec::new();
        for e in 0..5 {
            let (k, v) = (format!("Key{e}"), format!("0x{:08x}, {e}", s * 5 + e));
            text.push_str(&format!("\t{k} \t=  {v}\t\r\n"));
            pairs.push((k, v));
        }
        text.push_str("; comment\r\nnoequals\r\n = novalue-key\r\nnovalue =\r\n\r\n");
        expected.push((name, pairs));
    }
    text.push_str("[HIGHWAYINTERSECTIONINFO_0X00000000]\nLate=ignored\n");
    let file = MemFile::new(&text);
    let ini = ini_on(&file);
    let mut got: Vec<(String, Vec<(String, String)>)> = Vec::new();
    assert!(ini.enum_sections(|s, _| got.push((s.to_string(), entries(&ini, s).unwrap()))));
    // Sections come in lowercased-name order, which for these names is their file order.
    assert_eq!(got.len(), SECTIONS);
    assert!(got == expected, "the enumeration differs from the file's sections and entries");
    assert_eq!(ini.map_builds.get(), 1);
}
