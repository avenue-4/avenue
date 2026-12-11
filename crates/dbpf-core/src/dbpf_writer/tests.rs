use super::*;
use crate::dbpf::DBPF;
use std::io::Cursor;

/// The creation and modification time every test writes: the time the engine's deterministic clock reports.
const STAMP: u32 = 1_000_000_000;

#[test]
fn test_create_empty_dbpf() {
    let mut buf = Vec::new();
    let mut cursor = Cursor::new(&mut buf);
    let mut w = DBPFWriter::new(STAMP);
    w.flush(&mut cursor, STAMP).unwrap();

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

    let mut w = DBPFWriter::new(STAMP);
    let tgi = TGI { type_id: 0x100, group_id: 0x200, instance_id: 0x300 };
    w.write_record(&mut cursor, tgi, b"hello world").unwrap();
    w.flush(&mut cursor, STAMP).unwrap();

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

    let mut w = DBPFWriter::new(STAMP);
    for i in 0..5u32 {
        let tgi = TGI { type_id: i + 1, group_id: 0, instance_id: 0 };
        let data = format!("record_{i}");
        w.write_record(&mut cursor, tgi, data.as_bytes()).unwrap();
    }
    w.flush(&mut cursor, STAMP).unwrap();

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

    let mut w = DBPFWriter::new(STAMP);
    let tgi1 = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let tgi2 = TGI { type_id: 2, group_id: 0, instance_id: 0 };

    w.write_record(&mut cursor, tgi1, b"first").unwrap();
    w.write_record(&mut cursor, tgi2, b"second").unwrap();
    assert!(w.delete_record(&tgi1));
    assert!(!w.delete_record(&tgi1)); // already deleted
    w.flush(&mut cursor, STAMP).unwrap();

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

    let mut w = DBPFWriter::new(STAMP);
    let tgi = TGI { type_id: 1, group_id: 0, instance_id: 0 };

    w.write_record(&mut cursor, tgi, b"original").unwrap();
    w.write_record(&mut cursor, tgi, b"replaced").unwrap();
    w.flush(&mut cursor, STAMP).unwrap();

    let data = cursor.into_inner().clone();
    let mut reader = Cursor::new(&data);
    let dbpf = DBPF::read(&mut reader).unwrap();
    assert_eq!(dbpf.entry_count(), 1);

    let entry = dbpf.get_entry(&tgi).unwrap();
    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(&content, b"replaced");
}

#[test]
fn test_hole_management() {
    let mut w = DBPFWriter::new(STAMP);
    assert_eq!(w.hole_count(), 0);

    w.free_space(100, 50);
    w.free_space(200, 30);
    assert_eq!(w.hole_count(), 2);
    assert_eq!(w.free_space_total(), 80);

    // Allocate from smallest fitting hole (30 bytes at 200)
    let offset = w.allocate_space(25).unwrap();
    assert_eq!(offset, 200);
    // Remainder (5 bytes) becomes a new hole
    assert_eq!(w.hole_count(), 2);

    // Allocate exactly 50 bytes from the 50-byte hole
    let offset = w.allocate_space(50).unwrap();
    assert_eq!(offset, 100);
    assert_eq!(w.hole_count(), 1); // only the 5-byte remainder

    // No hole big enough, allocate from EOF
    let eof = w.file_length;
    let offset = w.allocate_space(100).unwrap();
    assert_eq!(offset, eof);
}

#[test]
fn test_compressed_write_read() {
    let mut buf = vec![0u8; 16384];
    let mut cursor = Cursor::new(&mut buf);

    let mut w = DBPFWriter::new(STAMP);
    w.enable_compression_all(true);

    let tgi = TGI { type_id: 0xAA, group_id: 0xBB, instance_id: 0xCC };
    // Data that compresses well
    let data: Vec<u8> = (0..1000).map(|i| (i % 10).trunc::<u8>()).collect();
    w.write_record(&mut cursor, tgi, &data).unwrap();
    w.flush(&mut cursor, STAMP).unwrap();

    let written = cursor.into_inner().clone();
    let mut reader = Cursor::new(&written);
    let dbpf = DBPF::read(&mut reader).unwrap();

    let entry = dbpf.get_entry(&tgi).unwrap();
    assert!(entry.compressed);
    assert!(entry.size < 1000); // should be smaller when compressed

    let content = dbpf.read_entry(&mut reader, entry).unwrap();
    assert_eq!(content, data);
}

fn written_file(w: &mut DBPFWriter, records: &[(TGI, Vec<u8>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    for (tgi, data) in records {
        w.write_record(&mut cursor, *tgi, data).unwrap();
    }
    w.flush(&mut cursor, STAMP).unwrap();
    cursor.into_inner()
}

#[test]
fn test_compressed_prefix_is_total_length_and_dir_has_size() {
    let mut w = DBPFWriter::new(STAMP);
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
    let mut w = DBPFWriter::new(STAMP);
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
    let mut w = DBPFWriter::new(STAMP);
    w.free_space(100, 50);
    w.free_space(300, 50);
    assert_eq!(w.hole_count(), 1);
}

#[test]
fn test_from_dbpf_keeps_header_and_holes() {
    let mut w = DBPFWriter::new(STAMP);
    w.set_user_version(3, 4);
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    let mut cursor = Cursor::new(Vec::new());
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap();
    w.write_record(&mut cursor, b, &[2u8; 64]).unwrap();
    w.delete_record(&a);
    w.flush(&mut cursor, STAMP).unwrap();
    let holes_before = w.hole_count();
    assert!(holes_before > 0);

    let file = cursor.into_inner();
    let mut reader = Cursor::new(&file);
    let dbpf = DBPF::read(&mut reader).unwrap();
    let w2 = DBPFWriter::from_dbpf(&dbpf, &mut reader).unwrap();
    assert_eq!(w2.hole_count(), holes_before);
    assert_eq!(&w2.header[12..20], &[3, 0, 0, 0, 4, 0, 0, 0]);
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
    let mut cursor = Cursor::new(Vec::new());
    DBPFWriter::new(STAMP).flush(&mut cursor, STAMP).unwrap();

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
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new(STAMP);
    let tgi = TGI { type_id: 0x100, group_id: 0x200, instance_id: 0x300 };
    w.write_record(&mut cursor, tgi, b"hello world").unwrap();
    w.flush(&mut cursor, STAMP).unwrap();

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

    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new(STAMP);
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap();
    w.write_record(&mut cursor, b, &[2u8; 40]).unwrap();
    w.delete_record(&a);
    w.flush(&mut cursor, STAMP).unwrap();
    let ours = cursor.into_inner();

    let field = |h: &[u8], off: usize| u32::from_le_bytes(h[off..off + 4].try_into().unwrap());
    assert_eq!(&ours[0..4], b"DBPF");
    assert_eq!(&ours[0..4], &original[0..4]);
    // major, minor, user major, user minor, flags, created, modified (the fixture was written under the
    // engine's deterministic clock, whose time is `STAMP`), index major, index minor, reserved tail.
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
    let mut cursor = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new(STAMP);
    w.enable_compression_by_type(3, true);
    let a = TGI { type_id: 1, group_id: 0, instance_id: 0 };
    let b = TGI { type_id: 2, group_id: 0, instance_id: 0 };
    let c = TGI { type_id: 3, group_id: 7, instance_id: 9 };
    w.write_record(&mut cursor, a, &[1u8; 64]).unwrap(); // 96..160
    w.write_record(&mut cursor, b, &[2u8; 40]).unwrap(); // 160..200
    w.write_record(&mut cursor, c, &[0u8; 100]).unwrap(); // compressed, from 200
    w.delete_record(&a); // hole (offset 96, size 64)
    w.flush(&mut cursor, STAMP).unwrap();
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
    assert_eq!(u32::try_from(file.len()).unwrap(), end + 60);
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

fn word(file: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(file[at..at + 4].try_into().unwrap())
}

fn set_word(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn key(type_id: u32) -> TGI {
    TGI { type_id, group_id: 0, instance_id: 0 }
}

/// A writer continuing `file`, read from the same bytes.
fn reopen(file: &[u8]) -> io::Result<DBPFWriter> {
    let dbpf = DBPF::read(&mut Cursor::new(file)).unwrap();
    DBPFWriter::from_dbpf(&dbpf, &mut Cursor::new(file))
}

/// Every record of `file` but the DIR record, sorted by key.
fn records(file: &[u8]) -> Vec<(TGI, Vec<u8>)> {
    let dir = TGI { type_id: DIR_TYPE, group_id: DIR_GROUP, instance_id: DIR_INSTANCE };
    let mut c = Cursor::new(file);
    let d = DBPF::read(&mut c).unwrap();
    let mut out: Vec<_> =
        d.entries.iter().filter(|e| e.tgi != dir).map(|e| (e.tgi, d.read_entry(&mut c, e).unwrap())).collect();
    out.sort_by_key(|(t, _)| *t);
    out
}

/// `file` with its hole fields pointing at a hole table appended at its end.
fn with_holes(mut file: Vec<u8>, holes: &[(u32, u32)]) -> Vec<u8> {
    let at = file.len().trunc::<u32>();
    let count = holes.len().trunc::<u32>();
    for (offset, size) in holes {
        file.extend(words(&[*offset, *size]));
    }
    set_word(&mut file, 48, count);
    set_word(&mut file, 52, at);
    set_word(&mut file, 56, count * 8);
    file
}

/// Two 64-byte records, a at 96..160 and b at 160..224, then the 2-entry index at 224..264; no holes.
fn two_records() -> Vec<u8> {
    let mut w = DBPFWriter::new(STAMP);
    let file = written_file(&mut w, &[(key(1), vec![1; 64]), (key(2), vec![2; 64])]);
    assert_eq!((file.len(), word(&file, 40), word(&file, 48)), (264, 224, 0));
    file
}

/// Behaviour: an imported hole that covers a live record, the index table or the hole table itself is dropped,
/// so a record of exactly that size is appended instead of overwriting live bytes, and every record survives
/// the next flush. Why: holes are handed out blindly; one over live data silently corrupts the save.
#[test]
fn imported_holes_over_live_data_are_dropped() {
    let base = two_records();
    // Over b, straddling a and b, over the index, over the appended hole table (264..272).
    for hole in [(160u32, 64u32), (150, 20), (224, 40), (264, 8)] {
        let mut cursor = Cursor::new(with_holes(base.clone(), &[hole]));
        let mut w = reopen(cursor.get_ref()).unwrap();
        assert_eq!(w.hole_count(), 0, "hole {hole:?} is not handed out");
        let data = vec![3u8; hole.1 as usize];
        w.write_record(&mut cursor, key(3), &data).unwrap();
        w.flush(&mut cursor, STAMP).unwrap();
        let expected = vec![(key(1), vec![1; 64]), (key(2), vec![2; 64]), (key(3), data)];
        assert_eq!(records(cursor.get_ref()), expected, "hole {hole:?}");
    }
}

/// Behaviour: of two imported holes that overlap each other only the first is kept, and an empty hole is not
/// kept at all. Why: two records placed in overlapping holes overwrite each other.
#[test]
fn overlapping_and_empty_imported_holes_are_dropped() {
    // b at 196..206 and free space at 96..196 that no table lists: index at 206..226, hole table at 226..234.
    let mut w = DBPFWriter::new(STAMP);
    w.set_hole_use_flags(0);
    let mut cursor = Cursor::new(Vec::new());
    w.write_record(&mut cursor, key(1), &[1; 100]).unwrap();
    w.write_record(&mut cursor, key(2), &[2; 10]).unwrap();
    w.delete_record(&key(1));
    w.flush(&mut cursor, STAMP).unwrap();
    let base = cursor.into_inner();
    assert_eq!((base.len(), word(&base, 40), word(&base, 52)), (234, 206, 226));

    let mut cursor = Cursor::new(with_holes(base.clone(), &[(96, 60), (120, 50), (100, 0)]));
    let mut w = reopen(cursor.get_ref()).unwrap();
    assert_eq!((w.hole_count(), w.free_space_total()), (1, 60));
    w.write_record(&mut cursor, key(3), &[3; 60]).unwrap();
    w.write_record(&mut cursor, key(4), &[4; 50]).unwrap();
    w.flush(&mut cursor, STAMP).unwrap();
    let expected = vec![(key(2), vec![2; 10]), (key(3), vec![3; 60]), (key(4), vec![4; 50])];
    assert_eq!(records(cursor.get_ref()), expected);
}

/// Behaviour: header metadata the writer would later free space by is checked on import; an index size that
/// is not 20 bytes per entry, a hole table size that matches neither its count nor the writer's one-spare-entry
/// layout, or a hole table region over a live record is refused. Why: the next flush frees exactly those
/// regions, so a lying field turns live records into free space.
#[test]
fn inconsistent_table_metadata_is_refused() {
    // Patches (header word, value) of `two_records` that must be refused.
    fn refused(patch: &[(usize, u32)]) {
        let mut file = two_records();
        for &(at, value) in patch {
            set_word(&mut file, at, value);
        }
        let err = reopen(&file).err().unwrap_or_else(|| panic!("{patch:?} must be refused"));
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{patch:?}: {err}");
    }
    // Index size of 41 bytes for 2 entries.
    refused(&[(44, 41)]);
    // No holes, but an 8-byte table region over record b.
    refused(&[(48, 0), (52, 160), (56, 8)]);
    // No holes, but a 12-byte table.
    refused(&[(48, 0), (52, 0), (56, 12)]);
    // A one-entry table inside record a.
    refused(&[(48, 1), (52, 100), (56, 8)]);
}

/// Behaviour: the header the writer reads must be the one the archive was read with. Why: the writer would
/// otherwise trust another file's index layout.
#[test]
fn header_of_another_file_is_refused() {
    let dbpf = DBPF::read(&mut Cursor::new(two_records())).unwrap();
    let mut other = Cursor::new(Vec::new());
    DBPFWriter::new(STAMP).flush(&mut other, STAMP).unwrap();
    let err = DBPFWriter::from_dbpf(&dbpf, &mut other).err().expect("refused");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

/// A file laid out by hand: header, the index at 96 with one entry per (offset, size) of `entries`, then zeros
/// up to `len`.
fn handmade(entries: &[(u32, u32)], len: usize) -> Vec<u8> {
    let count = entries.len().trunc::<u32>();
    let mut file = DBPFWriter::new(STAMP).header.to_vec();
    set_word(&mut file, 36, count);
    set_word(&mut file, 40, if count == 0 { 0 } else { 96 });
    set_word(&mut file, 44, count * 20);
    for (i, (offset, size)) in entries.iter().enumerate() {
        file.extend(words(&[i.trunc::<u32>() + 1, 0, 0, *offset, *size]));
    }
    file.resize(len, 0);
    file
}

/// Behaviour: the whole index is checked before a writer is built: a record inside the header, inside the index
/// table, past the end of the file, or overlapping another record is refused; empty records may sit anywhere.
/// Why: replacing one of two records that share bytes frees the bytes the other still uses.
#[test]
fn records_over_other_data_are_refused() {
    // Two entries in a 200-byte file: the index takes 96..136.
    fn refused(entries: &[(u32, u32)]) {
        let err = reopen(&handmade(entries, 200)).err().unwrap_or_else(|| panic!("{entries:?} must be refused"));
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{entries:?}: {err}");
    }
    refused(&[(136, 20), (150, 20)]); // overlapping records
    refused(&[(50, 10), (136, 10)]); // inside the header
    refused(&[(100, 10), (136, 10)]); // inside the index table
    refused(&[(136, 10), (190, 20)]); // past the end
    for entries in [[(136u32, 20u32), (156, 20)], [(0, 0), (136, 20)], [(100, 0), (180, 20)]] {
        assert!(reopen(&handmade(&entries, 200)).is_ok(), "{entries:?}");
    }
}

/// Behaviour: when placing the hole table consumes a whole hole, the header keeps the allocated size, one entry
/// more than it lists, and such a file reopens and keeps working. Why: this is the writer's own byte layout.
#[test]
fn hole_table_with_one_spare_entry_reopens() {
    // a at 96..104 is freed; the index is appended at 114..134 and the 8-byte table takes a's whole hole.
    let mut w = DBPFWriter::new(STAMP);
    let mut cursor = Cursor::new(Vec::new());
    w.write_record(&mut cursor, key(1), &[1; 8]).unwrap();
    w.write_record(&mut cursor, key(2), &[2; 10]).unwrap();
    w.delete_record(&key(1));
    w.flush(&mut cursor, STAMP).unwrap();
    assert_eq!(&cursor.get_ref()[48..60], &words(&[0, 96, 8])[..]);

    let mut w = reopen(cursor.get_ref()).unwrap();
    assert_eq!(w.hole_count(), 0);
    w.write_record(&mut cursor, key(3), &[3; 8]).unwrap();
    w.flush(&mut cursor, STAMP).unwrap();
    assert_eq!(records(cursor.get_ref()), vec![(key(2), vec![2; 10]), (key(3), vec![3; 8])]);
}

/// A stream that fails its next write when `fail` is set, and otherwise writes to `inner`.
struct FailOnce {
    inner: Cursor<Vec<u8>>,
    fail: bool,
}

impl Write for FailOnce {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if std::mem::take(&mut self.fail) {
            return Err(io::Error::other("disk full"));
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Seek for FailOnce {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// Behaviour: after a write fails, the writer refuses every later write and flush, even once the stream works
/// again, and leaves the stream untouched. Why: the failed write already changed the index and the free space,
/// so a later flush would publish an index that does not match the file.
#[test]
fn writer_fails_closed_after_a_failed_write() {
    let mut w = DBPFWriter::new(STAMP);
    let mut stream = FailOnce { inner: Cursor::new(Vec::new()), fail: false };
    w.write_record(&mut stream, key(1), b"first").unwrap();
    stream.fail = true;
    assert!(w.write_record(&mut stream, key(1), b"second").is_err());
    let before = stream.inner.get_ref().clone();

    let err = w.write_record(&mut stream, key(2), b"third").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Other);
    assert_eq!(w.flush(&mut stream, STAMP).unwrap_err().kind(), io::ErrorKind::Other);
    assert_eq!(stream.inner.get_ref(), &before, "nothing is written after the failure");
}

/// A stream that accepts every write and keeps nothing.
struct Discard;

impl Write for Discard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Discard {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Ok(0)
    }
}

/// Behaviour: space that would end past the 32-bit offsets is refused without changing the file length or the
/// holes, and a write that hits the limit latches the writer shut. Why: a wrapped offset places the record over
/// the header and the start of the file.
#[test]
fn allocation_past_32_bits_is_refused() {
    let mut w = DBPFWriter::new(STAMP);
    w.file_length = u32::MAX - 4;
    assert_eq!(w.allocate_space(4).unwrap(), u32::MAX - 4);
    assert_eq!(w.file_length, u32::MAX);

    w.file_length = u32::MAX - 4;
    assert_eq!(w.allocate_space(5).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(w.file_length, u32::MAX - 4);

    w.free_space(u32::MAX - 3, 8);
    assert!(w.allocate_space(4).is_err(), "splitting this hole would wrap");
    assert_eq!((w.hole_count(), w.free_space_total()), (1, 8));

    let mut w = DBPFWriter::new(STAMP);
    w.file_length = u32::MAX - 4;
    assert_eq!(w.write_record(&mut Discard, key(1), &[1; 10]).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert!(!w.has_record(&key(1)));
    assert_eq!(w.write_record(&mut Discard, key(2), &[2; 1]).unwrap_err().kind(), io::ErrorKind::Other);
}

/// Behaviour: a length the format cannot store is refused instead of truncated. Why: a truncated size indexes
/// only the low bits of the record.
#[cfg(target_pointer_width = "64")]
#[test]
fn lengths_past_32_bits_are_refused() {
    let max = usize::try_from(u32::MAX).unwrap();
    assert_eq!(checked_len(max).unwrap(), u32::MAX);
    assert_eq!(checked_len(max + 1).unwrap_err().kind(), io::ErrorKind::InvalidInput);
}

/// Behaviour: the free-space total saturates instead of overflowing. Why: it is a report, and must never panic.
#[test]
fn free_space_total_saturates() {
    let mut w = DBPFWriter::new(STAMP);
    w.free_space(96, u32::MAX - 10);
    w.free_space(100, 20);
    assert_eq!(w.free_space_total(), u32::MAX);
}
