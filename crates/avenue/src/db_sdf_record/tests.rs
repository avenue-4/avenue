use super::*;
use crate::db_segment::IID_IGZ_PERSIST_DB_RECORD;
use av_iface::IID_IGZ_PERSIST_DB_SERIAL_RECORD;
use framework::object::RoleLookup;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("sc4port-sdf-{}-{}", std::process::id(), name));
    d.to_string_lossy().into_owned()
}

fn key() -> PersistResourceKey {
    PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 }
}

/// Mode 1 reads the file through the serial getters, seeks, and refuses writes; Init twice
/// fails; `CloseInternal` closes it.
#[test]
fn read_mode() {
    let p = tmp("read.bin");
    std::fs::write(&p, [1u8, 0, 0, 0, 0xaa, 0xbb, 7, 0, 0, 0]).unwrap();
    let r = DBSDFRecord::new(None);
    assert_eq!(r.get_size(), u32::MAX, "closed: -1");
    assert!(r.init(&key(), &EngineString::from_str(&p), SDF_READ));
    assert_eq!(r.access_flags(), 1);
    assert_eq!(PersistDBRecord::get_key(&*r), key());
    assert!(!r.init(&key(), &EngineString::from_str(&p), SDF_READ), "already open");
    assert_eq!(r.get_size(), 10);
    let mut v = 0u32;
    assert!(r.get_field_uint32(&mut v));
    assert_eq!(v, 1);
    let mut two = [0u8; 2];
    assert_eq!(PersistDBSDFRecord::read(&*r, &mut two, 2), 2);
    assert_eq!(two, [0xaa, 0xbb]);
    assert_eq!(r.get_position(), 6);
    assert!(r.seek_relative(-2));
    let mut pos = 0;
    assert!(r.tell(&mut pos));
    assert_eq!(pos, 4);
    assert!(r.seek_absolute(6));
    assert!(r.get_field_uint32(&mut v));
    assert_eq!(v, 7);
    assert!(!r.get_field_uint32(&mut v), "past the end");
    assert!(!r.set_field_uint32(5), "mode 1 does not write");
    assert_eq!(PersistDBSDFRecord::write(&*r, &[1]), 0);
    assert!(!r.seek(11, 0), "past the length");
    assert!(r.seek(0, 0));
    let name = r.name();
    assert_eq!(name.unwrap().as_str(), "sc4port-sdf-".to_string() + &std::process::id().to_string() + "-read.bin");
    let ext = r.extension();
    assert_eq!(ext.unwrap().as_str(), ".bin");
    assert!(r.close_internal());
    assert!(!r.close_internal(), "not open");
    assert!(r.name().is_none());
    std::fs::remove_file(&p).unwrap();
}

/// Mode 3 writes over an existing file (disposition 0 does not create one); Close without a
/// segment is 0; the Drop's `AbortInternal` closes the file, leaving the bytes.
#[test]
fn write_mode_needs_an_existing_file() {
    let p = tmp("write.bin");
    let _ = std::fs::remove_file(&p);
    let r = DBSDFRecord::new(None);
    assert!(!r.init(&key(), &EngineString::from_str(&p), SDF_WRITE), "disposition 0 does not create");
    assert_eq!(r.access_flags(), 2);
    std::fs::write(&p, b"xxxxxx").unwrap();
    let r = DBSDFRecord::new(None);
    assert!(r.init(&key(), &EngineString::from_str(&p), SDF_WRITE));
    assert!(r.set_field_uint32(0x0403_0201));
    assert!(!r.seek_absolute(0), "only mode 1 seeks");
    let mut b = [0u8; 1];
    assert!(!r.get_field_uint8_ref(&mut b[0]), "mode 3 does not read");
    PersistDBSDFRecord::flush(&*r);
    assert!(!PersistDBRecord::close(&*r), "no segment");
    drop(r);
    assert_eq!(std::fs::read(&p).unwrap(), b"\x01\x02\x03\x04xx");
    std::fs::remove_file(&p).unwrap();
}

/// Mode 2 truncates the file over a backup: Abort puts the backup back, Close keeps the new
/// bytes. A mode outside 1..3 fails.
#[test]
fn read_write_mode_backup() {
    let p = tmp("rw.bin");
    std::fs::write(&p, b"old").unwrap();
    let r = DBSDFRecord::new(None);
    assert!(r.init(&key(), &EngineString::from_str(&p), SDF_READ_WRITE));
    assert_eq!(std::fs::read(&p).unwrap().len(), 0, "truncated");
    assert!(r.set_field_void(b"new!"));
    assert!(r.abort_internal());
    assert_eq!(r.mode(), 0);
    assert_eq!(std::fs::read(&p).unwrap(), b"old");
    let r = DBSDFRecord::new(None);
    assert!(r.init(&key(), &EngineString::from_str(&p), SDF_READ_WRITE));
    assert!(r.set_field_void(b"new!"));
    assert!(r.close_internal());
    assert_eq!(std::fs::read(&p).unwrap(), b"new!");
    let r = DBSDFRecord::new(None);
    assert!(!r.init(&key(), &EngineString::from_str(&p), 7));
    assert!(!r.is_open());
    std::fs::remove_file(&p).unwrap();
}

/// The interface lookup: the SDF face, the serial record, the record and `Object`.
#[test]
fn query_interface() {
    let r = DBSDFRecord::new(None);
    assert!(r.clone().by_id(IID_IGZ_PERSIST_DB_SDF_RECORD).unwrap().role::<dyn PersistDBSDFRecord>().is_some());
    assert!(r.clone().by_id(IID_IGZ_PERSIST_DB_SERIAL_RECORD).unwrap().role::<dyn PersistDBSerialRecord>().is_some());
    assert!(r.clone().by_id(IID_IGZ_PERSIST_DB_RECORD).unwrap().role::<dyn PersistDBRecord>().is_some());
    assert!(r.clone().by_id(0x1234).is_none());
    assert!(r.as_igz_persist_db_record().is_some());
    assert!(!r.set_size(4));
}

/// interface answers `0xc51b11cb` for the output stream and `0x051b11bd` for the input stream. Both streams read and write fields as stored, via `SetFieldVoid`/`GetFieldVoid`, in little endian.
#[test]
fn stream_faces_round_trip() {
    let p = tmp("stream.bin");
    std::fs::write(&p, b"").unwrap();
    let w = DBSDFRecord::new(None);
    assert!(w.init(&key(), &EngineString::from_str(&p), SDF_READ_WRITE));
    let o = w.clone().by_id(0xc51b_11cb).unwrap().role::<dyn OStream>().unwrap();
    assert!(o.set_uint16(0x1234));
    assert!(o.set_uint32(0xdead_beef));
    assert!(o.set_float32(1.5));
    assert!(w.close_internal());
    assert_eq!(std::fs::read(&p).unwrap(), [0x34, 0x12, 0xef, 0xbe, 0xad, 0xde, 0, 0, 0xc0, 0x3f]);
    let r = DBSDFRecord::new(None);
    assert!(r.init(&key(), &EngineString::from_str(&p), SDF_READ));
    let i = r.clone().by_id(0x051b_11bd).unwrap().role::<dyn IStream>().unwrap();
    let (mut a, mut b, mut c) = (0u16, 0u32, 0f32);
    assert!(i.get_uint16(&mut a) && i.get_uint32(&mut b) && i.get_float32(&mut c));
    assert_eq!((a, b, c), (0x1234, 0xdead_beef, 1.5));
    assert!(!i.get_uint8(&mut 0), "past the end");
    std::fs::remove_file(&p).unwrap();
}
