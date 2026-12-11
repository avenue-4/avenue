use super::*;
use std::io::Cursor;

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

    // Entry 1: DIR record at offset 136, size 16
    data.extend_from_slice(&DIR_TYPE.to_le_bytes());
    data.extend_from_slice(&DIR_GROUP.to_le_bytes());
    data.extend_from_slice(&DIR_INSTANCE.to_le_bytes());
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
