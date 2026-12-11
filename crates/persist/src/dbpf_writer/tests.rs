use super::*;
use crate::dbpf::DBPF;
use std::io::Cursor;

#[test]
fn test_create_empty_dbpf() {
    let mut buf = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    let mut w = DBPFWriter::new();
    w.flush(&mut cursor).unwrap();

    let data = cursor.into_inner().clone();
    assert!(data.len() >= 96);
    assert_eq!(&data[0..4], b"DBPF");

    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 0);
}

#[test]
fn test_write_and_read_record() {
    let mut buf = vec![0u8; 4096];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new();
    let tgi = TGI { type_id: 0x100, group_id: 0x200, instance_id: 0x300 };
    w.write_record(&mut cursor, tgi, b"hello world").unwrap();
    w.flush(&mut cursor).unwrap();

    let data = cursor.into_inner().clone();
    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 1);

    let entry = dbpf.get_entry(&tgi).unwrap();
    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(&content, b"hello world");
}

#[test]
fn test_write_multiple_records() {
    let mut buf = vec![0u8; 8192];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new();
    for i in 0..5u32 {
        let tgi = TGI { type_id: i + 1, group_id: 0, instance_id: 0 };
        let data = format!("record_{i}");
        w.write_record(&mut cursor, tgi, data.as_bytes()).unwrap();
    }
    w.flush(&mut cursor).unwrap();

    let data = cursor.into_inner().clone();
    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 5);

    for i in 0..5u32 {
        let tgi = TGI { type_id: i + 1, group_id: 0, instance_id: 0 };
        let entry = dbpf.get_entry(&tgi).unwrap();
        let content = dbpf.read_entry(&mut reader, entry).unwrap();
        assert_eq!(content, format!("record_{i}").as_bytes());
    }
}

#[test]
fn test_delete_record() {
    let mut buf = vec![0u8; 8192];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new();
    let tgi1 = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let tgi2 = TGI { type_id: 2, group_id: 0, instance_id: 0 };

    w.write_record(&mut cursor, tgi1, b"first").unwrap();
    w.write_record(&mut cursor, tgi2, b"second").unwrap();
    assert!(w.delete_record(&tgi1));
    assert!(!w.delete_record(&tgi1)); // already deleted
    w.flush(&mut cursor).unwrap();

    let data = cursor.into_inner().clone();
    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 1);
    assert!(dbpf.get_entry(&tgi1).is_none());

    let entry = dbpf.get_entry(&tgi2).unwrap();
    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(&content, b"second");
}

#[test]
fn test_replace_record() {
    let mut buf = vec![0u8; 8192];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new();
    let tgi = TGI { type_id: 1, group_id: 0, instance_id: 0 };

    w.write_record(&mut cursor, tgi, b"original").unwrap();
    w.write_record(&mut cursor, tgi, b"replaced").unwrap();
    w.flush(&mut cursor).unwrap();

    let data = cursor.into_inner().clone();
    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 1);

    let entry = dbpf.get_entry(&tgi).unwrap();
    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(&content, b"replaced");
}

fn key(type_id: u32) -> TGI {
    TGI { type_id, group_id: 0, instance_id: 0 }
}

/// Where each of `keys` was stored in `file`.
fn offsets(file: &[u8], keys: &[TGI]) -> Vec<u32> {
    let dbpf = DBPF::read(&mut Cursor::new(file)).unwrap();
    keys.iter().map(|k| dbpf.get_entry(k).unwrap().offset).collect()
}

#[test]
fn test_hole_management() {
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    assert_eq!(w.hole_count(), 0);

    // 50 bytes at 96, a separator at 146, 30 bytes at 147, a separator at 177; the file ends at 178.
    w.write_record(&mut cursor, key(1), &[1; 50]).unwrap();
    w.write_record(&mut cursor, key(2), &[2]).unwrap();
    w.write_record(&mut cursor, key(3), &[3; 30]).unwrap();
    w.write_record(&mut cursor, key(4), &[4]).unwrap();
    w.delete_record(&key(1));
    w.delete_record(&key(3));
    assert_eq!(w.hole_count(), 2);
    assert_eq!(w.free_space_total(), 80);

    // Takes the smallest fitting hole (30 bytes at 147); the 5-byte remainder becomes a new hole.
    w.write_record(&mut cursor, key(5), &[5; 25]).unwrap();
    assert_eq!(w.hole_count(), 2);
    // Exactly fills the 50-byte hole at 96, leaving only the remainder.
    w.write_record(&mut cursor, key(6), &[6; 50]).unwrap();
    assert_eq!(w.hole_count(), 1);
    // No hole big enough: appended at the end of the file.
    w.write_record(&mut cursor, key(7), &[7; 100]).unwrap();
    w.flush(&mut cursor).unwrap();

    assert_eq!(offsets(cursor.get_ref(), &[key(5), key(6), key(7)]), [147, 96, 178]);
}

#[test]
fn test_compressed_write_read() {
    let mut buf = vec![0u8; 16384];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new();
    w.enable_compression_all(true);

    let tgi = TGI { type_id: 0xAA, group_id: 0xBB, instance_id: 0xCC };
    // Data that compresses well
    let data: Vec<u8> = (0..1000).map(|i| (i % 10).trunc::<u8>()).collect();
    w.write_record(&mut cursor, tgi, &data).unwrap();
    w.flush(&mut cursor).unwrap();

    let written = cursor.into_inner().clone();
    let mut reader = Cursor::new(&written);
    let dbpf = DBPF::read(&mut reader).unwrap();

    let entry = dbpf.get_entry(&tgi).unwrap();
    assert!(entry.compressed);
    assert!(entry.size < 1000); // should be smaller when compressed

    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(content, data);
}

#[test]
fn test_read_real_dat() {
    // Skip when the game is not installed.
    let Some(path) = framework::install_dir::game_data_dir().map(|d| d.join("SimCity_1.dat")) else { return };
    let Ok(file) = std::fs::File::open(path) else { return };
    let mut reader = std::io::BufReader::new(file);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert!(dbpf.entry_count() > 0);

    // Read first entry
    let first = &dbpf.entries[0];
    let data = dbpf.read_entry(&mut reader, first).unwrap();
    assert_ne!(data, [] as [u8; 0]);
}

fn written_file(w: &mut DBPFWriter, records: &[(TGI, Vec<u8>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    for (tgi, data) in records {
        w.write_record(&mut cursor, *tgi, data).unwrap();
    }
    w.flush(&mut cursor).unwrap();
    cursor.into_inner()
}

#[test]
fn test_compressed_prefix_is_total_length_and_dir_has_size() {
    let mut w = DBPFWriter::new();
    w.enable_compression_all(true);
    let tgi = TGI { type_id: 1, group_id: 2, instance_id: 3 };
    let data: Vec<u8> = (0..1000).map(|i| (i % 10).trunc::<u8>()).collect();
    let file = written_file(&mut w, &[(tgi, data.clone())]);

    let mut reader = Cursor::new(&file);
    let dbpf = DBPF::read(&mut reader).unwrap();
    let entry = dbpf.get_entry(&tgi).unwrap();
    let raw = dbpf.read_entry_raw(&mut reader, entry).unwrap();
    assert_eq!(u32::from_le_bytes(raw[0..4].try_into().unwrap()), entry.size);
    assert_eq!(entry.decompressed_size, Some(1000));
}

#[test]
fn test_compression_size_and_ratio_rules() {
    let mut w = DBPFWriter::new();
    w.enable_compression_all(true);
    let small = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let noisy = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    let mut state: u32 = 7;
    let noise: Vec<u8> = (0..4000)
        .map(|_| {
            state = state.wrapping_mul(1103515245).wrapping_add(12345);
            (state >> 16).trunc::<u8>()
        })
        .collect();
    let file = written_file(&mut w, &[(small, vec![0u8; 49]), (noisy, noise)]);

    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    assert!(!dbpf.get_entry(&small).unwrap().compressed);
    assert!(!dbpf.get_entry(&noisy).unwrap().compressed);
}

#[test]
fn test_holes_keyed_by_size_like_original() {
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.write_record(&mut cursor, key(1), &[1; 50]).unwrap();
    w.write_record(&mut cursor, key(2), &[2]).unwrap();
    w.write_record(&mut cursor, key(3), &[3; 50]).unwrap();
    w.delete_record(&key(1));
    w.delete_record(&key(3));
    assert_eq!((w.hole_count(), w.free_space_total()), (1, 50));
}

#[test]
fn test_from_dbpf_keeps_header_and_holes() {
    let mut w = DBPFWriter::new();
    w.set_user_version(3, 4);
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    let mut cursor = Cursor::new(Vec::new());
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap();
    w.write_record(&mut cursor, b, &[2u8; 64]).unwrap();
    w.delete_record(&a);
    w.flush(&mut cursor).unwrap();
    let holes_before = w.hole_count();
    assert!(holes_before > 0);

    let file = cursor.into_inner();
    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    let mut reader = Cursor::new(file);
    let mut w2 = DBPFWriter::from_dbpf(&dbpf, &mut reader).unwrap();
    assert_eq!(w2.hole_count(), holes_before);
    w2.flush(&mut reader).unwrap();
    assert_eq!(&reader.get_ref()[12..20], &[3, 0, 0, 0, 4, 0, 0, 0]);
}

/// Behaviour: `new` stamps the creation and modification times from the platform clock, `flush` refreshes only
/// the modification time, and a writer made from a file keeps that file's creation time. Why: the wrapper is the
/// only place the engine's clock reaches the DBPF writer.
#[test]
fn clock_stamps_creation_and_modification_times() {
    let times = |f: &[u8]| {
        let at = |o: usize| u32::from_le_bytes(f[o..o + 4].try_into().unwrap());
        (at(24), at(28))
    };
    let _clock = framework::clock::deterministic_on_this_thread(true);
    let pinned = framework::clock::c_time().trunc::<u32>();
    let mut cursor = Cursor::new(Vec::new());
    DBPFWriter::new().flush(&mut cursor).unwrap();
    assert_eq!(times(cursor.get_ref()), (pinned, pinned));

    // A file created at 5 and modified at 9, reopened: the creation time stays, the modification time is now.
    let mut file = cursor.into_inner();
    file[24..28].copy_from_slice(&5u32.to_le_bytes());
    file[28..32].copy_from_slice(&9u32.to_le_bytes());
    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    let mut cursor = Cursor::new(file);
    DBPFWriter::from_dbpf(&dbpf, &mut cursor).unwrap().flush(&mut cursor).unwrap();
    assert_eq!(times(cursor.get_ref()), (5, pinned));
}

/// Little-endian bytes of a list of u32 words, used to spell expected files as literals.
fn words(ws: &[u32]) -> Vec<u8> {
    ws.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Behaviour: a writer flushed with no records produces exactly the 96-byte header and nothing else.
/// Why: this is the canonical DBPF 1.0 / index 7.0 header the game writes for an empty package: magic, major 1,
/// index major version 7 at offset 32, created/modified stamps, and every count/offset/size field zero.
#[test]
fn test_empty_file_is_exactly_the_canonical_header() {
    let _clock = framework::clock::deterministic_on_this_thread(true);
    let mut cursor = Cursor::new(Vec::new());
    DBPFWriter::new().flush(&mut cursor).unwrap();

    let mut expected = Vec::new();
    expected.extend_from_slice(b"DBPF");
    // major 1, minor 0, user major 0, user minor 0, flags 0, created, modified, index major 7,
    // index count 0, index offset 0, index size 0, hole count 0, hole offset 0, hole size 0, index minor 0.
    expected.extend(words(&[1, 0, 0, 0, 0, 1_000_000_000, 1_000_000_000, 7, 0, 0, 0, 0, 0, 0, 0]));
    expected.extend(words(&[0; 8]));
    assert_eq!(cursor.into_inner(), expected);
}

/// Behaviour: one uncompressed record is stored right after the header and indexed by a single 20-byte entry
/// placed after the data; the header points at that index. Why: the record, index and header positions are the
/// on-disk layout other DBPF readers (and the original game) depend on.
#[test]
fn test_single_record_file_is_exact_bytes() {
    let _clock = framework::clock::deterministic_on_this_thread(true);
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    let tgi = TGI { type_id: 0x100, group_id: 0x200, instance_id: 0x300 };
    w.write_record(&mut cursor, tgi, b"hello world").unwrap();
    w.flush(&mut cursor).unwrap();

    let mut expected = Vec::new();
    expected.extend_from_slice(b"DBPF");
    // index count 1, index offset 107 (96 + 11 data bytes), index size 20, no holes.
    expected.extend(words(&[1, 0, 0, 0, 0, 1_000_000_000, 1_000_000_000, 7, 1, 107, 20, 0, 0, 0, 0]));
    expected.extend(words(&[0; 8]));
    expected.extend_from_slice(b"hello world");
    // index entry: type, group, instance, offset 96, size 11.
    expected.extend(words(&[0x100, 0x200, 0x300, 96, 11]));
    assert_eq!(cursor.into_inner(), expected);
}

/// Behaviour: the header fields that do not depend on content match the header of a save written by the
/// original game, and the content-dependent fields follow the same rules (index size = count * 20, hole size =
/// count * 8). Why: saves must stay byte-compatible with the original's DBPF layout.
#[test]
fn test_header_agrees_with_original_save_fixture() {
    // Relative to the package folder, which cargo test makes the current directory.
    let path = std::path::Path::new("../../scenarios/fixtures/E2E-Big-City-10y.sc4");
    let Ok(mut file) = std::fs::File::open(path) else { return };
    let mut original = [0u8; 96];
    std::io::Read::read_exact(&mut file, &mut original).unwrap();

    let _clock = framework::clock::deterministic_on_this_thread(true);
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap();
    w.write_record(&mut cursor, b, &[2u8; 40]).unwrap();
    w.delete_record(&a);
    w.flush(&mut cursor).unwrap();
    let ours = cursor.into_inner();

    let field = |h: &[u8], off: usize| u32::from_le_bytes(h[off..off + 4].try_into().unwrap());
    assert_eq!(&ours[0..4], b"DBPF");
    assert_eq!(&ours[0..4], &original[0..4]);
    // major, minor, user major, user minor, flags, created, modified (the fixture was written under the
    // deterministic clock), index major, index minor, reserved tail.
    for off in [4, 8, 12, 16, 20, 24, 28, 32, 60] {
        assert_eq!(field(&ours, off), field(&original, off), "header field at offset {off}");
    }
    assert_eq!(&ours[64..96], &original[64..96]);
    assert_eq!(field(&original, 44), field(&original, 36) * 20);
    assert_eq!(field(&original, 56), field(&original, 48) * 8);
    assert_eq!(field(&ours, 44), field(&ours, 36) * 20);
    assert_eq!(field(&ours, 56), field(&ours, 48) * 8);
}

/// Behaviour: with a deleted record and a compressed record, the flushed file reuses the freed space for the
/// compressed-set (DIR) record, appends a 3-entry index and a one-entry hole table, and the header describes them.
/// Why: exact positions of the index, hole table and DIR record are what other DBPF readers rely on.
#[test]
fn test_holes_and_compressed_set_exact_layout() {
    let _clock = framework::clock::deterministic_on_this_thread(true);
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.enable_compression_by_type(3, true);
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    let c = TGI { type_id: 3, group_id: 7, instance_id: 9 };
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap(); // 96..160
    w.write_record(&mut cursor, b, &[2u8; 40]).unwrap(); // 160..200
    w.write_record(&mut cursor, c, &[0u8; 100]).unwrap(); // compressed, from 200
    w.delete_record(&a); // hole (offset 96, size 64)
    w.flush(&mut cursor).unwrap();
    let file = cursor.into_inner();

    // The compressed record at 200: 4-byte total length prefix (15) + RefPack stream of 100 zero bytes.
    let packed_len = 15u32;
    let end = 200 + packed_len;
    assert_eq!(&file[200..204], &packed_len.to_le_bytes());
    assert_eq!(file[204..206], [0x10, 0xFB], "RefPack signature");
    // Layout: DIR record (16 bytes) reuses the freed 64-byte hole at 96 and leaves a 48-byte hole at 112; the
    // 3-entry index (60 bytes) goes at the end of the file; the 8-byte hole table reuses the start of the 48-byte
    // hole (112), leaving a 40-byte hole at 120, which is what the table lists.
    let index_offset = end;
    assert_eq!(file.len() as u32, end + 60);
    let mut expected = Vec::new();
    expected.extend_from_slice(b"DBPF");
    expected.extend(words(&[1, 0, 0, 0, 0, 1_000_000_000, 1_000_000_000, 7, 3, index_offset, 60, 1, 112, 8, 0]));
    expected.extend(words(&[0; 8]));
    assert_eq!(&file[0..96], &expected[..]);

    // DIR record at 96: type, group, instance, decompressed size of the single compressed record.
    assert_eq!(&file[96..112], &words(&[3, 7, 9, 100])[..]);
    // Hole table at 112: offset 120, size 40.
    assert_eq!(&file[112..120], &words(&[120, 40])[..]);
    // Index sorted by type: b, c, DIR.
    let mut index = Vec::new();
    index.extend(words(&[2, 0, 0, 160, 40]));
    index.extend(words(&[3, 7, 9, 200, packed_len]));
    index.extend(words(&[0xE86B1EEF, 0xE86B1EEF, 0x286B1F03, 96, 16]));
    assert_eq!(&file[index_offset as usize..], &index[..]);
    assert_eq!(&file[160..200], &[2u8; 40][..]);
}
