//! The reader through the engine's path: `persist::dbpf` reads as before.

use super::*;
use std::io::{Cursor, ErrorKind};

fn make_minimal_dbpf() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"DBPF");
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&[0u8; 12]); // user major, minor, flags
    data.extend_from_slice(&[0u8; 8]); // dates
    data.extend_from_slice(&7u32.to_le_bytes()); // index_major
    data.extend_from_slice(&1u32.to_le_bytes()); // index_count
    data.extend_from_slice(&96u32.to_le_bytes()); // index_offset
    data.extend_from_slice(&20u32.to_le_bytes()); // index_size
    data.resize(96, 0);
    // Entry: type=1, group=2, instance=3, offset=120, size=5
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&2u32.to_le_bytes());
    data.extend_from_slice(&3u32.to_le_bytes());
    data.extend_from_slice(&120u32.to_le_bytes());
    data.extend_from_slice(&5u32.to_le_bytes());
    data.resize(120, 0);
    data.extend_from_slice(b"hello");
    data
}

#[test]
fn test_read_dbpf() {
    let buf = make_minimal_dbpf();
    let mut cursor = Cursor::new(&buf);
    let dbpf = DBPF::read(&mut cursor).unwrap();
    assert_eq!(dbpf.entry_count(), 1);
    assert_eq!(dbpf.compressed_entry_count(), 0);

    let tgi = TGI { type_id: 1, group_id: 2, instance_id: 3 };
    let entry = dbpf.get_entry(&tgi).unwrap();
    assert_eq!(entry.size, 5);
    assert!(!entry.compressed);

    let data = dbpf.read_entry(&mut cursor, entry).unwrap();
    assert_eq!(&data, b"hello");
}

#[test]
fn test_uncompressed_passthrough() {
    let buf = make_minimal_dbpf();
    let mut cursor = Cursor::new(&buf);
    let dbpf = DBPF::read(&mut cursor).unwrap();
    let tgi = TGI { type_id: 1, group_id: 2, instance_id: 3 };
    let entry = dbpf.get_entry(&tgi).unwrap();
    let data = dbpf.read_entry(&mut cursor, entry).unwrap();
    assert_eq!(&data, b"hello");
}

#[test]
fn test_dir_record_detection() {
    let mut data = Vec::new();
    data.extend_from_slice(b"DBPF");
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&[0u8; 12]);
    data.extend_from_slice(&[0u8; 8]);
    data.extend_from_slice(&7u32.to_le_bytes());
    // 2 entries: a resource + a DIR record
    data.extend_from_slice(&2u32.to_le_bytes()); // index_count
    data.extend_from_slice(&96u32.to_le_bytes()); // index_offset
    data.extend_from_slice(&40u32.to_le_bytes()); // index_size (2*20)
    data.resize(96, 0);

    // Entry 0: resource at offset 136, size 10
    data.extend_from_slice(&0xAAu32.to_le_bytes());
    data.extend_from_slice(&0xBBu32.to_le_bytes());
    data.extend_from_slice(&0xCCu32.to_le_bytes());
    data.extend_from_slice(&156u32.to_le_bytes()); // offset after DIR data
    data.extend_from_slice(&10u32.to_le_bytes());

    // Entry 1: DIR record (type, group, instance of the directory of compressed records) at offset 136, size 16
    data.extend_from_slice(&0xE86B_1EEFu32.to_le_bytes());
    data.extend_from_slice(&0xE86B_1EEFu32.to_le_bytes());
    data.extend_from_slice(&0x286B_1F03u32.to_le_bytes());
    data.extend_from_slice(&136u32.to_le_bytes());
    data.extend_from_slice(&16u32.to_le_bytes());

    // DIR record data at 136: marks (0xAA, 0xBB, 0xCC) as compressed, decomp size 500
    data.resize(136, 0);
    data.extend_from_slice(&0xAAu32.to_le_bytes());
    data.extend_from_slice(&0xBBu32.to_le_bytes());
    data.extend_from_slice(&0xCCu32.to_le_bytes());
    data.extend_from_slice(&500u32.to_le_bytes());

    // Pad to resource offset 156
    data.resize(156, 0);
    data.extend_from_slice(&[0u8; 10]); // resource data

    let mut cursor = Cursor::new(&data);
    let dbpf = DBPF::read(&mut cursor).unwrap();
    assert_eq!(dbpf.entry_count(), 2);
    assert_eq!(dbpf.compressed_entry_count(), 1);

    let tgi = TGI { type_id: 0xAA, group_id: 0xBB, instance_id: 0xCC };
    let entry = dbpf.get_entry(&tgi).unwrap();
    assert!(entry.compressed);
    assert_eq!(entry.decompressed_size, Some(500));
}

/// A 48-byte header with the given index count and offset.
fn header(count: u32, offset: u32) -> Vec<u8> {
    let mut b = DBPF_MAGIC.to_vec();
    // major, minor, user major/minor, flags, created, modified, index major
    b.extend([1u32, 0, 0, 0, 0, 0, 0, 7].iter().flat_map(|v| v.to_le_bytes()));
    b.extend(count.to_le_bytes());
    b.extend(offset.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b
}

/// An index count that cannot fit the file is rejected before the entry table is allocated, with the same error.
#[test]
fn index_count_larger_than_file_is_rejected() {
    let err = DBPF::read(&mut Cursor::new(header(u32::MAX, 36))).err().expect("rejected");
    assert_eq!((err.kind(), err.to_string()), (ErrorKind::InvalidData, "DBPF index does not fit the file".into()));
}

/// An index offset past the end of the file is rejected, with the same error.
#[test]
fn index_offset_past_end_is_rejected() {
    let err = DBPF::read(&mut Cursor::new(header(0, 9999))).err().expect("rejected");
    assert_eq!((err.kind(), err.to_string()), (ErrorKind::InvalidData, "DBPF index does not fit the file".into()));
}

/// An index shorter than its count fails at the first missing entry with the end-of-stream error.
#[test]
fn index_shorter_than_its_count_fails_at_the_missing_entry() {
    let mut b = header(2, 48);
    for v in [1u32, 2, 3, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    assert_eq!(DBPF::read(&mut Cursor::new(b)).err().expect("rejected").kind(), ErrorKind::UnexpectedEof);
}

/// An entry whose range runs past the end of the file fails cleanly, with the same error; one inside reads.
#[test]
fn entry_past_end_is_rejected() {
    let mut b = header(1, 52);
    b.extend([0xaa, 0xbb, 0xcc, 0xdd]);
    for v in [1u32, 2, 3, 48, 4] {
        b.extend(v.to_le_bytes());
    }
    let mut c = Cursor::new(b);
    let d = DBPF::read(&mut c).unwrap();
    let mut e = d.get_entry(&TGI { type_id: 1, group_id: 2, instance_id: 3 }).unwrap().clone();
    assert_eq!(d.read_entry_raw(&mut c, &e).unwrap(), [0xaa, 0xbb, 0xcc, 0xdd]);
    e.size = u32::MAX;
    let err = d.read_entry_raw(&mut c, &e).err().expect("rejected");
    assert_eq!(
        (err.kind(), err.to_string()),
        (ErrorKind::InvalidData, "DBPF entry runs past the end of the file".into())
    );
}

/// A compressed entry whose `RefPack` stream is corrupt reports the decoder's error under the same text.
#[test]
fn corrupt_compressed_entry_reports_the_refpack_error() {
    // Entry 0 at 96: size prefix, then a stream declaring 9 bytes that holds a 4-literal command and a stop.
    let payload = [15u8, 0, 0, 0, 0x10, 0xFB, 0, 0, 9, 0xE0, 1, 2, 3, 4, 0xFC];
    let payload_len = u32::try_from(payload.len()).unwrap();
    let dir = [1u32, 2, 3, 9];
    let mut b = header(2, 96);
    b.resize(96, 0);
    b.extend(payload);
    let dir_at = 96 + payload_len;
    b.extend(dir.iter().flat_map(|v| v.to_le_bytes()));
    let index_at = dir_at + 16;
    b[40..44].copy_from_slice(&index_at.to_le_bytes());
    for v in [1u32, 2, 3, 96, payload_len, 0xE86B_1EEF, 0xE86B_1EEF, 0x286B_1F03, dir_at, 16] {
        b.extend(v.to_le_bytes());
    }
    let mut c = Cursor::new(b);
    let d = DBPF::read(&mut c).unwrap();
    let e = d.get_entry(&TGI { type_id: 1, group_id: 2, instance_id: 3 }).unwrap().clone();
    assert!(e.compressed);
    let err = d.read_entry(&mut c, &e).err().expect("rejected");
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert_eq!(err.to_string(), "RefPack decompression failed: decompressed size exceeds declared length");
}
