use super::*;

#[test]
fn read_entry_keeps_empty_values_and_enum_drops_them() {
    let ini = IniFile::from_bytes(b"[Config]\r\nKey=\r\nkey=second\r\n; c=d\r\n=x\r\n[Next]\r\n");
    // `read_entry` returns the value of the first matching key, even when that value is empty.
    assert_eq!(ini.read_entry("config", "KEY").as_deref(), Some(""));
    assert_eq!(ini.read_entry("Config", "c"), None);
    // EnumEntries drops empty keys and values.
    assert_eq!(ini.entries("Config"), vec![("key".to_string(), "second".to_string())]);
}

#[test]
fn the_flag_is_read_from_allow_text_as_key() {
    let a = HitIniFile::new(b"[Config]\nAllowTextAsKey=true\n");
    a.init_db_segments();
    assert!(a.allow_text_as_keys());
    let b = HitIniFile::new(b"[Config]\nAllowTextAsKeys=true\n");
    b.init_db_segments();
    assert!(!b.allow_text_as_keys());
}

#[test]
fn case_mapping_is_ascii_and_bytes_are_kept() {
    let ini = IniFile::from_bytes(b"[Se\xC7\xE3o]\nA=\xFF\n");
    assert!(ini.section_exists("Se\u{C7}\u{E3}o"));
    assert!(!ini.section_exists("se\u{E7}\u{E3}o"));
    assert_eq!(ini.read_entry("Se\u{C7}\u{E3}o", "a").as_deref(), Some("\u{FF}"));
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sc4_hitini_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn with_hitman() -> Rc<super::super::hitman::HitMan> {
    com::reset_thread_registries();
    let hm = super::super::hitman::HitMan::new();
    com::add_service::<Rc<super::super::hitman::HitMan>>(ids::SERVICE_HITMAN, hm.clone());
    hm
}

#[test]
fn packed_entry_with_a_missing_file_stops_with_true() {
    let hm = with_hitman();
    let ini = HitIniFile::new(b"[Hidden]\n7=x\n");
    // A missing file still counts as success: the call returns true, no segment is attached, and the section's keys are not hidden.
    assert!(ini.process_packed_db_segment_entry(5, "0x1;Hidden;/no/such/file.dat"));
    assert!(hm.find_db_segment(5).is_none());
    assert!(ini.hidden_segments.borrow().is_empty());
    com::reset_thread_registries();
}

#[test]
fn packed_entry_with_an_existing_file_adds_the_segment_and_hides_keys() {
    let hm = with_hitman();
    let dir = temp_dir("packed");
    let file = dir.join("seg.dat");
    std::fs::write(&file, b"not a dbpf").unwrap();
    let ini = HitIniFile::new(b"[Hidden]\n7=x\n9=y\n");
    assert!(ini.process_packed_db_segment_entry(5, &format!("0x1;Hidden;{}", file.display())));
    assert!(hm.find_db_segment(5).is_some());
    assert_eq!(ini.hidden_segments.borrow().iter().copied().collect::<Vec<_>>(), vec![7, 9]);
    com::reset_thread_registries();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn directory_segment_init_fails_without_the_directory_and_shuts_down() {
    com::reset_thread_registries();
    let seg = DirectoryDbSegment::new();
    seg.set_allowed_id_positions(true, true);
    seg.add_extension_association(1, "wav");
    assert!(!seg.init_with_path(0x42, "/no/such/dir", true));
    // Shutdown leaves the segment uninitialized, clears the path, resets the group to 0 and the positions, and empties the map.
    assert!(!seg.is_initialized());
    assert!(!seg.is_open());
    assert_eq!(seg.get_path(), "");
    assert_eq!(seg.default_group(), 0);
    assert_eq!(seg.allowed_id_positions(), (true, false));
    assert!(seg.extensions().is_empty());
    // The segment ID is not reset by shutdown.
    assert_eq!(seg.get_segment_id(), 0x42);
    // Not initialized any more: Init runs again.
    assert!(!seg.init_with_path(0x43, "/no/such/dir", true));
    assert_eq!(seg.get_segment_id(), 0x43);
}

#[test]
fn directory_segment_init_opens_an_existing_directory() {
    com::reset_thread_registries();
    let dir = temp_dir("dirseg");
    let data = format!("{}/", dir.parent().unwrap().display());
    com::add_service::<String>(ids::SERVICE_FILESYSTEM, data.clone());
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    let seg = DirectoryDbSegment::new();
    // "%DataDirectory%" replaced with DDir(). On the Mac and Linux '\\' is made '/'; on
    // Windows the path is kept, since '\\' already ends it there (both separate folders), so no
    // '/' is appended.
    assert!(seg.init_with_path(7, &format!("%DataDirectory%{name}\\"), true));
    let end = if cfg!(windows) { "\\" } else { "/" };
    assert_eq!(seg.get_path(), format!("{data}{name}{end}"));
    assert!(seg.is_initialized());
    assert!(seg.is_open());
    assert_eq!(seg.get_segment_id(), 7);
    assert_eq!(seg.default_group(), 7);
    // Already initialized: false, nothing changes.
    assert!(!seg.init_with_path(8, "/elsewhere", true));
    assert_eq!(seg.get_segment_id(), 7);
    // SetPath is refused while open; Open again is true.
    assert!(!seg.set_path("/x"));
    assert!(seg.open(true, true));
    com::reset_thread_registries();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn set_segment_id_keeps_a_non_zero_default_group() {
    let seg = DirectoryDbSegment::new();
    assert!(seg.set_segment_id(3));
    assert!(seg.set_segment_id(4));
    assert_eq!((seg.get_segment_id(), seg.default_group()), (4, 3));
}

#[test]
fn open_needs_init_a_path_and_a_mode() {
    let seg = DirectoryDbSegment::new();
    assert!(!seg.open(true, false));
    assert!(seg.set_path(""));
    assert_eq!(seg.get_path(), "/");
    assert!(!seg.open(true, false));
    assert!(!seg.is_open());
}

#[test]
fn db_segments_entries_use_the_installed_directory_files_class() {
    let hm = with_hitman();
    thread_local! { static MADE: Cell<u32> = const { Cell::new(0) }; }
    fn factory() -> Rc<dyn Object> {
        MADE.with(|m| m.set(m.get() + 1));
        DirectoryDbSegment::new() as Rc<dyn Object>
    }
    set_directory_files_class(Some(factory));
    register_persist_stand_ins();
    set_directory_files_class(None);
    let ini = HitIniFile::new(b"[Config]\nAllowTextAsKey=true\n[DBSegments]\n0x10=0xa079ce1b;/no/dir\n[DBSegmentDirectoryFiles]\n0x10=0x2026960b:xa,0x29a5d1ec:wav\n");
    ini.init_db_segments();
    assert_eq!(MADE.with(std::cell::Cell::get), 1);
    let seg = hm.find_db_segment(0x10).and_then(|s| s.directory_files()).unwrap();
    let unk = seg.clone().as_unknown();
    let concrete = unk.clone().by_id(ids::IID_IGZUNKNOWN).and_then(directory_files_segment).unwrap();
    assert!(Rc::ptr_eq(&seg, &concrete));
    com::reset_thread_registries();
}
