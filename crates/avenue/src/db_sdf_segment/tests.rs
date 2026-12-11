use super::*;
use av_iface::IID_IGZ_PERSIST_DB_SEGMENT;
use framework::object::IID_OBJECT;
use framework::object::RoleLookup as _;

fn key(t: u32, g: u32, i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: t, group_id: g, instance_id: i }
}

fn tmpdir(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4port-dbsdf-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

fn segment(dir: &str) -> Rc<DBSegmentDirectoryFiles> {
    let s = DBSegmentDirectoryFiles::new();
    assert!(s.init_1());
    assert!(s.add_extension_association(0x1234, "tst"));
    assert!(s.add_extension_association(0x5678, "dat"));
    s.set_segment_id_value(0x77);
    assert!(s.set_path_str(dir));
    s
}

/// The extension map: insert keeps the first extension of a RESID, lookups are case-insensitive
/// and accept a leading '.', Copy adds what the target lacks.
#[test]
fn resid_extension_map() {
    let mut m = RESIDtoExtensionMap::default();
    assert!(m.add_resid_to_extension_association(1, "abc"));
    assert!(!m.add_resid_to_extension_association(1, "zzz"));
    assert!(m.add_resid_to_extension_association(2, "xy"));
    assert_eq!(m.resid_to_extension(1).as_deref(), Some("abc"));
    assert_eq!(m.resid_to_extension(9), None);
    assert_eq!(m.extension_to_resid("ABC"), Some(1));
    assert_eq!(m.extension_to_resid(".xy"), Some(2));
    assert_eq!(m.extension_to_resid("xyz"), None);
    assert_eq!(m.extension_to_resid("..xy"), None);
    let mut n = RESIDtoExtensionMap::default();
    n.add_resid_to_extension_association(1, "keep");
    n.copy_from(&m);
    assert_eq!(n.resid_to_extension(1).as_deref(), Some("keep"));
    assert_eq!(n.size(), 2);
    n.erase_all();
    assert_eq!(n.size(), 0);
}

/// `SetPath`: platform separators, one trailing '/', refused while open; Path/GetPath agree.
#[test]
fn set_path_appends_separator() {
    let s = DBSegmentDirectoryFiles::new();
    assert!(s.set_path_str("/tmp/x"));
    assert_eq!(s.path(), "/tmp/x/");
    assert!(s.set_path_str("/tmp/y/"));
    assert_eq!(s.path(), "/tmp/y/");
    assert!(s.set_path_str(""));
    assert_eq!(s.path(), "/");
    let mut out = EngineString::new();
    PersistDBSegment::get_path(&*s, &mut out);
    assert_eq!(out.as_str(), "/");
}

/// `SetSegmentID` stores the segment ID and the default group only while it is 0.
#[test]
fn segment_id_sets_default_group_once() {
    let s = DBSegmentDirectoryFiles::new();
    assert!(PersistDBSegment::set_segment_id(&*s, 5));
    assert_eq!((s.get_segment_id(), s.group_id()), (5, 5));
    PersistDBSegment::set_segment_id(&*s, 6);
    assert_eq!((s.get_segment_id(), s.group_id()), (6, 5));
    s.set_default_group_id(9);
    assert_eq!(s.group_id(), 9);
}

/// `GetKeyFromFileName`: ID at the start (8 = instance, 16 = group too), at the end, text as key
/// (CRC24 | 0xff000000), unknown extension, short names.
#[test]
fn key_from_file_name_rules() {
    let s = segment("/tmp/none");
    s.set_default_group_id(0xAA);
    let k = s.get_key_from_file_name("0000001f", "tst").unwrap();
    assert_eq!((k.type_id, k.group_id, k.instance_id), (0x1234, 0xAA, 0x1f));
    let k = s.get_key_from_file_name("0000002000000003_suffix", ".tst").unwrap();
    assert_eq!((k.group_id, k.instance_id), (3, 0x20));
    // 12 hex digits at the start: the instance only (the group needs 16).
    let k = s.get_key_from_file_name("00000020abcd", "dat").unwrap();
    assert_eq!((k.type_id, k.group_id, k.instance_id), (0x5678, 0xAA, 0x20));
    assert!(s.get_key_from_file_name("0000001f", "nope").is_none());
    assert!(s.get_key_from_file_name("short", "tst").is_none());
    assert!(s.get_key_from_file_name("zz00001f", "tst").is_none());
    // The ID at the end needs its own position.
    assert!(s.get_key_from_file_name("name_0000001f", "tst").is_none());
    s.set_allowed_id_positions_flags(false, true);
    let k = s.get_key_from_file_name("name_0000001f", "tst").unwrap();
    assert_eq!((k.group_id, k.instance_id), (0xAA, 0x1f));
    let k = s.get_key_from_file_name("name_0000001000000002", "tst").unwrap();
    assert_eq!((k.instance_id, k.group_id), (0x10, 2));
    s.set_allowed_id_positions_flags(true, false);
    assert!(s.get_key_from_file_name("some name", "tst").is_none());
    s.set_allow_text_as_key(true);
    let k = s.get_key_from_file_name("some name", "tst").unwrap();
    assert_eq!(k.instance_id, framework::hash::crc24(b"some name", false) | 0xff00_0000);
    assert!(s.is_file_name_valid("/x/0000001f.tst"));
    assert!(!s.is_file_name_valid("/x/0000001f.zzz"));
}

/// getFileNameFromKey: the default group is left out of the name; others follow the instance.
#[test]
fn file_name_from_key() {
    let s = segment("/tmp/none");
    s.set_default_group_id(0xAA);
    assert_eq!(s.name_and_ext_from_key(&key(0x1234, 0xAA, 0x1f)), Some(("0000001f".into(), "tst".into())));
    assert_eq!(s.name_and_ext_from_key(&key(0x1234, 3, 0x1f)), Some(("0000001f00000003".into(), "tst".into())));
    assert_eq!(s.name_and_ext_from_key(&key(0x9999, 3, 0x1f)), None);
}

/// Open builds the key list from the files, ignoring those that are no key; the reading calls
/// (`TestForRecord`, `GetRecordSize`, `ReadRecord`, key list, file name/path) see them.
#[test]
fn open_builds_key_list_and_reads() {
    let dir = tmpdir("read");
    std::fs::write(format!("{dir}/0000000a.tst"), b"hello").unwrap();
    std::fs::write(format!("{dir}/0000000b.dat"), b"0123456789").unwrap();
    std::fs::write(format!("{dir}/notakey.txt"), b"x").unwrap();
    let s = segment(&dir);
    assert!(!s.is_open());
    assert!(s.open(true, false));
    assert!(s.is_open());
    assert!(s.open(false, true), "already open: true");
    assert_eq!(s.record_file_count(), 2);
    let k = key(0x1234, s.group_id(), 0xa);
    assert_eq!(s.test_for_record(&k), 1);
    assert_eq!(s.test_for_record(&key(0x1234, s.group_id(), 0xc)), 0);
    assert_eq!(s.get_record_size(&k), 5);
    assert_eq!(s.get_record_size(&key(1, 1, 1)), u32::MAX);
    assert_eq!(s.get_file_name_from_key(&k).as_deref(), Some("0000000a.tst"));
    assert_eq!(s.get_file_path_from_key(&k), Some(format!("{dir}/0000000a.tst")));
    let mut buf = [0u8; 16];
    let mut n = 3u32;
    assert_eq!(s.read_record(&k, buf.as_mut_ptr().cast::<c_void>(), &mut n), 3);
    assert_eq!((&buf[..3], n), (&b"hel"[..], 3));
    let mut n = 16u32;
    assert_eq!(s.read_record(&k, buf.as_mut_ptr().cast::<c_void>(), &mut n), 5);
    assert_eq!(&buf[..5], b"hello");
    let mut n = 16u32;
    assert_eq!(s.read_record(&k, std::ptr::null_mut(), &mut n), 5);
    assert_eq!(n, 0, "null buffer: size reported, *size 0");
    let mut n = 16u32;
    assert_eq!(s.read_record(&key(9, 9, 9), buf.as_mut_ptr().cast::<c_void>(), &mut n), u32::MAX);
    assert_eq!(n, 0);
    let list = persist::iface::PersistResourceKeyList::new();
    let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
    assert_eq!(s.get_resource_key_list(Some(&as_list), None), 2);
    assert_eq!(list.size(), 2);
    assert_eq!(s.get_record_count(None), 2);
    assert!(s.get_resource_key_list_2(&*list));
    let mut names = vec![Some(String::new()); 3];
    assert_eq!(s.enumerate_record_files(Some(&mut names), 3), 2);
    assert_eq!(s.enumerate_record_files(None, 0), 2);
    assert_eq!(s.close(), 1);
    assert!(!s.is_open());
    assert_eq!(s.record_file_count(), 0);
    assert_eq!(s.write_record(&k, std::ptr::null_mut(), 0), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Open is refused without Init, without a path or without a mode; Shutdown resets.
#[test]
fn open_preconditions_and_shutdown() {
    let s = DBSegmentDirectoryFiles::new();
    assert!(!s.open(true, false), "not initialized");
    assert!(s.init_1());
    assert!(!s.open(true, false), "no path");
    let dir = tmpdir("pre");
    assert!(s.set_path_str(&dir));
    assert!(!s.open(false, false), "no mode");
    assert!(s.open(true, false));
    assert!(!s.set_path_str("/elsewhere"), "SetPath refused while open");
    assert!(s.shutdown());
    assert!(!s.is_open());
    assert_eq!(s.path(), "");
    assert!(s.shutdown(), "twice");
    assert!(!s.open(true, false), "uninitialized again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Write mode: `CreateNewRecord` names the file after the key, the record writes it and Close
/// leaves it on disk; the entry exists and is deleted with its file; open records block the delete.
#[test]
fn create_write_close_and_delete() {
    let dir = tmpdir("write");
    let s = segment(&dir);
    s.set_default_group_id(0xAA);
    assert!(s.open(true, true));
    let k = key(0x1234, 0xAA, 0x42);
    // Mode 3 opens with disposition 0, which opens an existing file only, so the file has to be there.
    assert!(s.create_new_record(&k).is_none(), "disposition 0 does not create the file");
    assert_eq!(s.test_for_record(&k), 0);
    std::fs::write(format!("{dir}/00000042.tst"), b"").unwrap();
    let r = s.create_new_record(&k).unwrap();
    assert_eq!(r.get_key(), k);
    assert!(std::path::Path::new(&format!("{dir}/00000042.tst")).exists());
    assert_eq!(s.test_for_record(&k), 1);
    // A second open of the same key while the first is open is refused (any mode).
    assert!(s.open_record(&k, 1).is_none());
    assert_eq!(s.delete_record(&k), 0, "open records block the delete");
    let serial = r
        .clone()
        .by_id(av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD)
        .unwrap()
        .role::<dyn av_iface::PersistDBSerialRecord>()
        .unwrap();
    assert!(serial.set_field_void(b"abc"));
    assert_eq!(s.get_record_size(&k), 3);
    let mut r = Some(r);
    assert!(s.close_record_2(&mut r));
    assert!(r.is_none());
    assert_eq!(std::fs::read(format!("{dir}/00000042.tst")).unwrap(), b"abc");
    assert_eq!(s.get_record_size(&k), 3);
    // Reopen for reading, then abort it.
    let mut again = s.open_record(&k, 1);
    assert!(again.is_some());
    let mut buf = [0u8; 8];
    let mut n = 8;
    assert_eq!(s.read_record(&k, buf.as_mut_ptr().cast::<c_void>(), &mut n), 3);
    assert!(s.abort_record_2(&mut again));
    assert_eq!(s.delete_record(&k), 1);
    assert!(!std::path::Path::new(&format!("{dir}/00000042.tst")).exists());
    assert_eq!(s.test_for_record(&k), 0);
    assert_eq!(s.delete_record(&k), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `OpenRecord` modes: a missing entry refuses read, accepts read-write as a fresh file;
/// bit 2 wins over bit 0; no bit, none; read-write over an existing file keeps a backup that
/// Abort puts back.
#[test]
fn open_record_modes_and_abort_restores() {
    let dir = tmpdir("modes");
    std::fs::write(format!("{dir}/00000001.tst"), b"orig").unwrap();
    let s = segment(&dir);
    s.set_default_group_id(0xAA);
    assert!(s.open(true, true));
    let k = key(0x1234, 0xAA, 1);
    assert!(s.open_record(&k, 0).is_none(), "no mode bit");
    assert!(s.open_record(&key(0x1234, 0xAA, 2), 1).is_none(), "missing, read");
    let rec = s.open_record(&k, 3).expect("read-write wins");
    let serial = rec
        .clone()
        .by_id(av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD)
        .unwrap()
        .role::<dyn av_iface::PersistDBSerialRecord>()
        .unwrap();
    assert!(serial.set_field_void(b"new!"));
    // Another reader is refused while a read-write record is open; the size is the record's.
    assert!(s.open_record(&k, 1).is_none());
    assert_eq!(s.get_record_size(&k), 4);
    let mut n = 8;
    let mut buf = [0u8; 8];
    assert_eq!(s.read_record(&k, buf.as_mut_ptr().cast::<c_void>(), &mut n), u32::MAX, "one write record");
    assert_eq!(s.abort_record(Some(&rec)), 1);
    assert_eq!(std::fs::read(format!("{dir}/00000001.tst")).unwrap(), b"orig");
    assert_eq!(s.abort_record(Some(&rec)), 0, "no longer among the entry's records");
    // A missing entry through read-write has no file name (GetFileNameFromKey found none): the
    // path is the directory itself and the open fails, leaving no entry.
    let k2 = key(0x1234, 0xAA, 2);
    assert!(s.open_record(&k2, 2).is_none());
    assert_eq!(s.test_for_record(&k2), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two readers of one key are allowed (read after read), `CloseOpenRecords` on Close closes them.
#[test]
fn readers_share_a_key_and_close_closes_records() {
    let dir = tmpdir("readers");
    std::fs::write(format!("{dir}/00000001.tst"), b"data").unwrap();
    let s = segment(&dir);
    assert!(s.open(true, false));
    let k = key(0x1234, s.group_id(), 1);
    let (a, b) = (s.open_record(&k, 1), s.open_record(&k, 1));
    assert!(a.is_some() && b.is_some());
    assert_eq!(s.close(), 1);
    assert_eq!(s.close(), 1, "closed twice");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `GenerateNewKey` counts instances up from 1 skipping the used ones; not initialized, none.
#[test]
fn generate_new_key_skips_used() {
    let dir = tmpdir("gen");
    std::fs::write(format!("{dir}/00000001.tst"), b"x").unwrap();
    let s = DBSegmentDirectoryFiles::new();
    assert!(s.generate_new_key(0x1234).is_none());
    let s = segment(&dir);
    assert!(s.open(true, false));
    let k = s.generate_new_key(0x1234).unwrap();
    assert_eq!((k.type_id, k.group_id, k.instance_id), (0x1234, 0x77, 2));
    let k = s.generate_new_key(0x1234).unwrap();
    assert_eq!(k.instance_id, 3);
    s.update(|st| st.next_instance = u32::MAX);
    assert!(s.generate_new_key(0x1234).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `AddFile` adds an entry for a valid new file, removes (lower-case compare) an entry without
/// records, and keeps one with open records; `DoFileChangeCheck` syncs the map with the directory.
#[test]
fn add_file_and_file_change_check() {
    let dir = tmpdir("change");
    std::fs::write(format!("{dir}/00000001.tst"), b"x").unwrap();
    let s = segment(&dir);
    assert!(s.open(true, false));
    assert_eq!(s.record_file_count(), 1);
    assert!(!s.add_file("00000002.tst", true));
    assert_eq!(s.record_file_count(), 2);
    assert!(!s.add_file("garbage.tst", true), "no key");
    assert_eq!(s.record_file_count(), 2);
    assert!(s.add_file("00000002.tst", false));
    assert!(!s.add_file("00000002.tst", false));
    assert_eq!(s.record_file_count(), 1);
    // A new file appears, the old one goes: the check sees both.
    std::fs::write(format!("{dir}/0000000c.dat"), b"y").unwrap();
    std::fs::remove_file(format!("{dir}/00000001.tst")).unwrap();
    assert!(s.do_file_change_check());
    let k = key(0x5678, s.group_id(), 0xc);
    assert_eq!(s.test_for_record(&k), 1);
    assert_eq!(s.test_for_record(&key(0x1234, s.group_id(), 1)), 0);
    assert!(!s.do_file_change_check(), "nothing changed");
    let uninit = DBSegmentDirectoryFiles::new();
    assert!(!uninit.do_file_change_check());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `SetFileChangeDetection`: the period is at least 15 s; turning it on while initialized
/// starts the timer, off stops it; `GetFileChangeDetection` reports the flag.
#[test]
fn file_change_detection_flag_and_timer() {
    let s = DBSegmentDirectoryFiles::new();
    assert!(!s.get_file_change_detection());
    assert_eq!(s.file_change_period(), 120);
    assert!(s.set_file_change_detection(true, 3));
    assert!(s.get_file_change_detection());
    assert_eq!(s.file_change_period(), 15);
    assert!(!s.timer.is_running(), "not initialized: no timer");
    assert!(s.set_file_change_detection(false, 600));
    assert_eq!(s.file_change_period(), 600);
    assert!(s.init_1());
    assert!(s.set_file_change_detection(true, 20));
    assert!(s.timer.is_running());
    s.start_background_thread();
    assert!(s.timer.is_running(), "a running timer is left alone");
    assert!(s.set_file_change_detection(false, 20));
    assert!(!s.timer.is_running());
}

/// The registry callback: only for the segment's default group; tokens are trimmed, lower-cased,
/// "id:ext"; ":filenameasinstanceid" turns on text as key and is cut from the extension.
#[test]
fn registry_callback_fills_extension_map() {
    let s = DBSegmentDirectoryFiles::new();
    s.set_default_group_id(0x77);
    let data = &raw const *s as *mut c_void;
    create_db_segment_directory_files_callback(
        &EngineString::from_str("00000078"),
        &EngineString::from_str("1:foo"),
        data,
    );
    assert_eq!(s.extension_map().size(), 0, "another group");
    create_db_segment_directory_files_callback(
        &EngineString::from_str("77"),
        &EngineString::from_str(" 1A:Foo , 2B:bar:FileNameAsInstanceID,, 3C:baz"),
        data,
    );
    let m = s.extension_map();
    assert_eq!(m.resid_to_extension(0x1a).as_deref(), Some("foo"));
    assert_eq!(m.resid_to_extension(0x2b).as_deref(), Some("bar"));
    assert_eq!(m.resid_to_extension(0x3c).as_deref(), Some("baz"));
    assert_eq!(s.get_resid_to_extension_map(), m);
    assert!(s.st.get().allow_text_as_key);
}

/// The 3 argument Init: sets the ID, runs the registry callback (no registry: skipped), expands
/// "%Language%", needs the directory (Open for writing), and a second Init is refused; a missing
/// directory shuts it down again.
#[test]
fn init_with_path_opens_or_shuts_down() {
    let dir = tmpdir("init3");
    let s = DBSegmentDirectoryFiles::new();
    assert!(s.init_2(0x31, Some(&EngineString::from_str(&dir)), true));
    assert!(s.is_open());
    assert_eq!(s.get_segment_id(), 0x31);
    assert_eq!(s.group_id(), 0x31);
    assert!(!s.init_2(0x32, Some(&EngineString::from_str(&dir)), true), "already initialized");
    let t = DBSegmentDirectoryFiles::new();
    assert!(!t.init_2(1, Some(&EngineString::from_str(&format!("{dir}/missing"))), true));
    assert!(!t.is_open());
    assert!(!t.st.get().init, "Shutdown after the failure");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The interface lookup: the directory-files face, the segment face and Object; others none.
#[test]
fn query_interface_answers() {
    let s = DBSegmentDirectoryFiles::new();
    assert!(s.clone().by_id(IID_IGZPERSIST_DB_SEGMENT_DIRECTORY_FILES).is_some());
    assert!(s.clone().by_id(IID_IGZ_PERSIST_DB_SEGMENT).is_some());
    assert!(s.clone().by_id(IID_OBJECT).is_some());
    assert!(s.clone().by_id(0xdeadbeef).is_none());
    let face = s.role::<dyn PersistDBSegmentDirectoryFiles>().unwrap();
    assert!(face.set_allowed_id_positions(false, true));
    assert!(!s.st.get().allow_id_at_start && s.st.get().allow_id_at_end);
    assert!(s.role::<dyn PersistDBSegment>().is_some());
}
