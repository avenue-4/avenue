use super::*;

#[test]
fn test_parse_basic() {
    let mut ini = IniFile::new();
    ini.parse("[General]\nname=SimCity 4\nversion=1\n\n[Display]\nwidth=1024\nheight=768\n");
    assert_eq!(ini.read_entry("General", "name"), Some("SimCity 4"));
    assert_eq!(ini.read_number("General", "version", 0), 1);
    assert_eq!(ini.read_number("Display", "width", 0), 1024);
    assert_eq!(ini.read_number("Display", "height", 0), 768);
}

#[test]
fn test_case_insensitive_sections() {
    let mut ini = IniFile::new();
    ini.parse("[MySection]\nkey=value\n");
    assert_eq!(ini.read_entry("mysection", "key"), Some("value"));
    assert_eq!(ini.read_entry("MYSECTION", "key"), Some("value"));
    assert_eq!(ini.read_entry("MySection", "key"), Some("value"));
}

#[test]
fn test_write_entry() {
    let mut ini = IniFile::new();
    ini.write_entry("test", "key", "val");
    assert_eq!(ini.read_entry("test", "key"), Some("val"));
    ini.write_entry("test", "key", "new");
    assert_eq!(ini.read_entry("test", "key"), Some("new"));
}

#[test]
fn test_remove_entry() {
    let mut ini = IniFile::new();
    ini.write_entry("sec", "a", "1");
    ini.write_entry("sec", "b", "2");
    assert!(ini.remove_entry("sec", "a"));
    assert_eq!(ini.read_entry("sec", "a"), None);
    assert_eq!(ini.read_entry("sec", "b"), Some("2"));
}

#[test]
fn test_remove_section() {
    let mut ini = IniFile::new();
    ini.write_entry("sec1", "a", "1");
    ini.write_entry("sec2", "b", "2");
    assert!(ini.remove_section("sec1"));
    assert!(!ini.has_section("sec1"));
    assert!(ini.has_section("sec2"));
}

#[test]
fn test_comments_and_empty_lines() {
    let mut ini = IniFile::new();
    ini.parse("; comment\n# also comment\n\n[sec]\nkey=val\n");
    assert_eq!(ini.read_entry("sec", "key"), Some("val"));
    assert_eq!(ini.section_names().len(), 1);
}

#[test]
fn test_read_number_default() {
    let ini = IniFile::new();
    assert_eq!(ini.read_number("none", "x", 42), 42);
}

#[test]
fn test_read_bool() {
    let mut ini = IniFile::new();
    ini.parse("[flags]\non=1\noff=0\nyes=true\nno=false\n");
    assert!(ini.read_bool("flags", "on", false));
    assert!(!ini.read_bool("flags", "off", true));
    assert!(ini.read_bool("flags", "yes", false));
    assert!(!ini.read_bool("flags", "no", true));
    assert!(ini.read_bool("flags", "missing", true));
}

#[test]
fn test_save_load_roundtrip() {
    let dir = std::env::temp_dir().join("sc4_test_rz_ini");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("test.ini");
    let path_str = path.to_str().unwrap();

    let mut ini = IniFile::new();
    ini.set_path(path_str);
    ini.write_entry("game", "title", "SimCity 4");
    ini.write_number("game", "year", 2003);
    ini.write_entry("display", "resolution", "1920x1080");
    ini.save().unwrap();

    let loaded = IniFile::from_file(path_str).unwrap();
    assert_eq!(loaded.read_entry("game", "title"), Some("SimCity 4"));
    assert_eq!(loaded.read_number("game", "year", 0), 2003);
    assert_eq!(loaded.read_entry("display", "resolution"), Some("1920x1080"));

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn test_section_entries() {
    let mut ini = IniFile::new();
    ini.parse("[s]\na=1\nb=2\nc=3\n");
    let entries = ini.section_entries("s").unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries.get("b"), Some(&"2".to_string()));
}
