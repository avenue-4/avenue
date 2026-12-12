//! Exercises `avenue::db_segment`: setting a field variant on a serial record, reading a compressed record into a buffer too small to hold it (which goes through decompression), and database compaction reached from `Close` via `Flush`.
use framework::object::RoleLookup as _;
use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::rc::Rc;

use av_iface::{
    EngineString, PersistDBRecord, PersistDBSegment, PersistDBSerialRecord, PersistResourceKey, VariantInterface,
};
use av_lib::property::VariantCom;
use avenue::db_segment::DBSegmentPackedFile;
use framework::cast::*;

type Serial = Rc<dyn PersistDBSerialRecord>;

fn k(t: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: t, group_id: 0x100, instance_id: 7 }
}

fn serial(r: Option<&Rc<dyn PersistDBRecord>>) -> Serial {
    let r = r.expect("record");
    r.role::<dyn PersistDBSerialRecord>().expect("serial")
}

fn fresh(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("avenue-f11-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("seg.dat");
    std::fs::write(&p, b"").unwrap();
    p
}

fn open_seg(path: &std::path::Path, read: bool, write: bool) -> Rc<DBSegmentPackedFile> {
    let seg = DBSegmentPackedFile::new();
    assert!(seg.init());
    assert_eq!(seg.set_path(&EngineString::from_str(path.to_str().unwrap())), 1);
    assert!(PersistDBSegment::open(&*seg, read, write));
    seg
}

fn read_all(seg: &DBSegmentPackedFile, key: &PersistResourceKey) -> Option<Vec<u8>> {
    let size = seg.get_record_size(key);
    if size == u32::MAX {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let mut n = size;
    if seg.read_record(key, buf.as_mut_ptr().cast::<c_void>(), &mut n) == u32::MAX {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}

/// LCG bytes (incompressible) or a repetitive pattern (compressible).
fn fill(n: u32, seed: u32, rep: bool) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|i| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if rep { b"abcabcabd"[(i % 9) as usize] } else { (x >> 16).trunc::<u8>() }
        })
        .collect()
}

fn le(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn set_field_variant_writes_the_db_type_and_the_value() {
    let path = fresh("variant");
    let seg = open_seg(&path, false, true);
    let rec = seg.create_new_record(&k(0x11));
    assert!(rec.is_some());
    let s = serial(rec.as_ref());

    // Type 6 (uint32) -> DB 3; then the value.
    let v = VariantCom::new();
    v.set_val_uint32(0x0102_0304);
    assert_eq!(v.get_type(), 6);
    assert!(s.set_field_variant(&v));
    // Type 1 (bool) -> DB 11, one byte.
    let b = VariantCom::new();
    b.set_val_bool(true);
    assert!(s.set_field_variant(&b));
    // 0x800a (float32 array) -> DB 0x8009, the count, the elements.
    let f = VariantCom::new();
    let fl = [1.5f32, -2.0];
    f.set_float32_values(&fl);
    assert!(s.set_field_variant(&f));
    // 0x800e (Char array) -> DB 0x800c through SetFieldString (length + bytes).
    let c = VariantCom::new();
    c.ref_rz_char_2((b"Sim".as_ptr()).cast::<c_char>(), 3);
    assert_eq!(c.get_type(), 0x800e);
    assert!(s.set_field_variant(&c));
    // Type 0 (void) -> DB 0: only the type.
    let z = VariantCom::new();
    assert_eq!(z.get_type(), 0);
    assert!(s.set_field_variant(&z));
    // 0x8004 (uint16 array) with no element: the count 0 only.
    let e = VariantCom::new();
    e.set_uint16_values(&[]);
    assert!(s.set_field_variant(&e));

    let mut want = le(&[3, 0x0102_0304, 11]);
    want.push(1);
    want.extend(le(&[0x8009, 2]));
    want.extend(1.5f32.to_le_bytes());
    want.extend((-2.0f32).to_le_bytes());
    want.extend(le(&[0x800c, 3]));
    want.extend(b"Sim");
    want.extend(le(&[0, 0x8002, 0]));
    assert_eq!(s.get_size() as usize, want.len());

    // Read back through GetFieldVariant: the same types and values.
    assert!(s.seek_absolute(0));
    let mut out = None;
    assert!(s.get_field_variant(&mut out));
    assert_eq!(out.as_ref().unwrap().get_type(), 6);
    assert_eq!(out.as_ref().unwrap().as_uint32_2(), 0x0102_0304);
    assert!(s.get_field_variant(&mut out));
    assert_eq!(out.as_ref().unwrap().get_type(), 1);

    assert_eq!(seg.close_record(rec.as_ref()).trunc::<u8>(), 1);
    assert_eq!(read_all(&seg, &k(0x11)), Some(want));

    // A closed record refuses the type write: false, nothing written.
    assert!(!s.set_field_variant(&v));
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn compressed_record_into_a_small_buffer_gives_the_buffer_size_back() {
    let path = fresh("small");
    let seg = open_seg(&path, false, true);
    let mut data = fill(1000, 2, true);
    assert_eq!(seg.write_record(&k(0x22), data.as_mut_ptr().cast::<c_void>(), 1000), 1);
    assert_eq!(PersistDBSegment::close(&*seg), 1);

    let seg = open_seg(&path, true, false);
    assert_eq!(seg.get_record_size(&k(0x22)), 1000);
    // Too small: nothing decompressed, *size (and the result) as the caller gave it.
    let mut small = [0xeeu8; 10];
    let mut n = 10u32;
    assert_eq!(seg.read_record(&k(0x22), small.as_mut_ptr().cast::<c_void>(), &mut n), 10);
    assert_eq!(n, 10);
    assert_eq!(small, [0xee; 10]);
    // A zero size: 0, nothing written.
    let mut n = 0u32;
    assert_eq!(seg.read_record(&k(0x22), small.as_mut_ptr().cast::<c_void>(), &mut n), 0);
    assert_eq!(n, 0);
    // Large enough: the decompressed bytes and their length.
    let mut big = vec![0u8; 1200];
    let mut n = 1200u32;
    assert_eq!(seg.read_record(&k(0x22), big.as_mut_ptr().cast::<c_void>(), &mut n), 1000);
    assert_eq!(n, 1000);
    assert_eq!(&big[..1000], &data[..]);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

#[test]
fn close_compacts_a_file_with_holes_above_the_ratio() {
    let path = fresh("compact");
    let seg = open_seg(&path, false, true);
    let mut a = fill(1000, 1, false);
    let mut b = fill(1000, 3, false);
    let mut c = fill(1000, 4, false);
    let mut d = fill(1000, 5, true);
    for (t, v) in [(0x11, &mut a), (0x33, &mut b), (0x44, &mut c), (0x55, &mut d)] {
        assert_eq!(seg.write_record(&k(t), v.as_mut_ptr().cast::<c_void>(), 1000), 1);
    }
    // An empty record: an index entry (0, 0).
    let rec = seg.create_new_record(&k(0x66));
    assert!(rec.is_some());
    assert_eq!(seg.close_record(rec.as_ref()).trunc::<u8>(), 1);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let before = std::fs::read(&path).unwrap();
    assert_eq!(u32_at(&before, 0x30), 0, "no hole after the first session");

    // Two records deleted: 2000 bytes of holes, well above 15% of the file.
    let seg = open_seg(&path, true, true);
    assert_eq!(seg.delete_record(&k(0x33)), 1);
    assert_eq!(seg.delete_record(&k(0x44)), 1);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let after = std::fs::read(&path).unwrap();
    assert!(after.len() + 1500 < before.len(), "compacted: {} -> {}", before.len(), after.len());
    assert_eq!(u32_at(&after, 0x30), 0, "the compacted file has no hole");
    // The temp files (TempDBSegmentPackedFile_*) are gone.
    let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, vec![std::ffi::OsString::from("seg.dat")]);

    let seg = open_seg(&path, true, false);
    assert_eq!(read_all(&seg, &k(0x11)), Some(a));
    assert_eq!(read_all(&seg, &k(0x55)), Some(d), "the compressed record copied raw");
    assert_eq!(seg.test_for_record(&k(0x33)), 0);
    assert_eq!(seg.test_for_record(&k(0x44)), 0);
    // CopyDatabaseRecord skips a record whose ReadRecord gives 0 bytes (the original's).
    assert_eq!(seg.test_for_record(&k(0x66)), 0);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn flush_with_an_open_record_does_not_compact() {
    let path = fresh("flushopen");
    let seg = open_seg(&path, false, true);
    let mut a = fill(1000, 1, false);
    let mut b = fill(3000, 3, false);
    assert_eq!(seg.write_record(&k(0x11), a.as_mut_ptr().cast::<c_void>(), 1000), 1);
    assert_eq!(seg.write_record(&k(0x33), b.as_mut_ptr().cast::<c_void>(), 3000), 1);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let before = std::fs::read(&path).unwrap().len();

    let seg = open_seg(&path, true, true);
    assert_eq!(seg.delete_record(&k(0x33)), 1);
    let rec = seg.create_new_record(&k(0x77));
    assert!(rec.is_some());
    // Flush with the record open: the compaction step sees a non-zero state value and does nothing.
    assert!(seg.flush());
    assert!(seg.is_open());
    assert!(std::fs::read(&path).unwrap().len() >= before);
    assert!(u32_at(&std::fs::read(&path).unwrap(), 0x30) > 0, "the holes are still there");
    assert_eq!(seg.close_record(rec.as_ref()).trunc::<u8>(), 1);
    assert_eq!(PersistDBSegment::close(&*seg), 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
