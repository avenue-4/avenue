// Adversarial and boundary corpus for the DBPF reader and writer, the RefPack (QFS) coder behind
// them, the record/serializer field readers and the file-backed resource index. Every malformed
// input must come back as a clean error (or the documented tolerant result), never as a panic, an
// out-of-bounds access or an allocation driven by a lying header.

use std::io::{Cursor, ErrorKind, Seek, SeekFrom, Write};
use std::path::PathBuf;

use framework::refpack::{self, RefPackError};
use persist::dbpf::{DBPF, TGI, has_dbpf_magic_at_start, is_plugin_file_name};
use persist::fast_compression::{Compressor, FastCompression3};
use persist::serializer::{PersistSerializer, PersistWriter};
use persist::{
    DBPFWriter, FieldString, PersistResourceManager, ResourceKeyFilter, ResourceKeyFilterByType, ResourceKeyList,
    SerialRecord,
};

const DIR: TGI = TGI { type_id: 0xE86B_1EEF, group_id: 0xE86B_1EEF, instance_id: 0x286B_1F03 };

fn tgi(type_id: u32, group_id: u32, instance_id: u32) -> TGI {
    TGI { type_id, group_id, instance_id }
}

/// Deterministic xorshift32, so every corpus run sees the same bytes.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() as usize) % n.max(1)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next().to_le_bytes()[0]).collect()
    }
}

/// Text-like data that compresses well (RefPack keeps it under the 0.8 ratio).
fn compressible(n: usize) -> Vec<u8> {
    b"the quick brown fox jumps over the lazy dog; ".iter().copied().cycle().take(n).collect()
}

/// Writes `records` through a fresh writer and returns the finished file.
fn archive(records: &[(TGI, Vec<u8>)], compress_all: bool) -> Vec<u8> {
    let mut cur = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.enable_compression_all(compress_all);
    for (t, data) in records {
        w.write_record(&mut cur, *t, data).unwrap();
    }
    w.flush(&mut cur).unwrap();
    cur.into_inner()
}

/// A 96-byte header with the given index fields, as the game's writer lays it out.
fn header(major: u32, minor: u32, count: u32, index_offset: u32, index_size: u32) -> Vec<u8> {
    let mut h = vec![0u8; 96];
    h[0..4].copy_from_slice(b"DBPF");
    h[4..8].copy_from_slice(&major.to_le_bytes());
    h[8..12].copy_from_slice(&minor.to_le_bytes());
    h[32..36].copy_from_slice(&7u32.to_le_bytes());
    h[36..40].copy_from_slice(&count.to_le_bytes());
    h[40..44].copy_from_slice(&index_offset.to_le_bytes());
    h[44..48].copy_from_slice(&index_size.to_le_bytes());
    h
}

/// A file laid out by hand: header, then the index right after it, then the payloads in order.
/// Each index entry is (key, payload); `extra` entries are appended to the index verbatim as
/// (key, offset, size) and point wherever the test wants.
fn handmade(entries: &[(TGI, Vec<u8>)], extra: &[(TGI, u32, u32)]) -> Vec<u8> {
    let count = (entries.len() + extra.len()) as u32;
    let index_at = 96u32;
    let mut data_at = index_at + count * 20;
    let mut file = header(1, 0, count, index_at, count * 20);
    let mut payload = Vec::new();
    for (t, bytes) in entries {
        for v in [t.type_id, t.group_id, t.instance_id, data_at, bytes.len() as u32] {
            file.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(bytes);
        data_at += bytes.len() as u32;
    }
    for (t, offset, size) in extra {
        for v in [t.type_id, t.group_id, t.instance_id, *offset, *size] {
            file.extend_from_slice(&v.to_le_bytes());
        }
    }
    file.extend_from_slice(&payload);
    file
}

/// A DIR record body for (key, uncompressed size) pairs.
fn dir_body(list: &[(TGI, u32)]) -> Vec<u8> {
    let mut b = Vec::new();
    for (t, size) in list {
        for v in [t.type_id, t.group_id, t.instance_id, *size] {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b
}

/// A compressed record as stored: total length (LE) then the RefPack stream.
fn stored_compressed(stream: &[u8]) -> Vec<u8> {
    let mut r = ((stream.len() + 4) as u32).to_le_bytes().to_vec();
    r.extend_from_slice(stream);
    r
}

/// Reads every entry of `bytes` (when the index reads at all), never panicking; returns whether the
/// index read and how many entries read back.
fn read_everything(bytes: &[u8]) -> (bool, usize) {
    let mut c = Cursor::new(bytes);
    match DBPF::read(&mut c) {
        Err(_) => (false, 0),
        Ok(d) => {
            let ok = d.entries.iter().filter(|e| d.read_entry(&mut c, e).is_ok()).count();
            (true, ok)
        }
    }
}

fn sample_records() -> Vec<(TGI, Vec<u8>)> {
    vec![
        (tgi(0x6534_284A, 1, 1), b"plain".to_vec()),
        (tgi(0x6534_284A, 1, 2), compressible(600)),
        (tgi(0xCA63_E2A3, 7, 3), Rng(7).bytes(300)),
    ]
}

// ---------------------------------------------------------------------------------------------
// Truncation corpus
// ---------------------------------------------------------------------------------------------

/// Every prefix of a real written archive (header, records, DIR, index) either reads or fails
/// cleanly; only the complete file gives back every record intact.
#[test]
fn every_prefix_of_a_written_archive_reads_or_fails_cleanly() {
    let records = sample_records();
    let file = archive(&records, true);
    for cut in 0..file.len() {
        let (indexed, _) = read_everything(&file[..cut]);
        // The writer places the index after the records, so no strict prefix holds a whole index.
        assert!(!indexed, "a {cut}-byte prefix of a {}-byte file must not read", file.len());
    }
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    for (t, data) in &records {
        let e = d.get_entry(t).unwrap();
        assert_eq!(&d.read_entry(&mut c, e).unwrap(), data);
    }
}

/// Anything shorter than the 48 header bytes the reader needs is an error.
#[test]
fn prefixes_shorter_than_the_header_are_errors() {
    let file = archive(&sample_records(), false);
    for cut in 0..48 {
        assert!(DBPF::read(&mut Cursor::new(&file[..cut])).is_err(), "{cut}");
    }
}

/// With the index ahead of the payloads, a cut inside a payload still lets the index read; the
/// cut record (and only it, and those after it) fails with a clean error.
#[test]
fn cut_inside_a_record_fails_on_that_record_only() {
    let entries = vec![(tgi(1, 1, 1), vec![0xAA; 40]), (tgi(1, 1, 2), vec![0xBB; 40])];
    let file = handmade(&entries, &[]);
    let index_end = 96 + 2 * 20;
    for cut in index_end..file.len() {
        let mut c = Cursor::new(&file[..cut]);
        let d = DBPF::read(&mut c).expect("the index is whole");
        let first = d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 1)).unwrap());
        let second = d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 2)).unwrap());
        assert_eq!(first.is_ok(), cut >= index_end + 40, "cut {cut}");
        assert!(second.is_err(), "cut {cut}");
        let err = second.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData, "a range past the end is rejected before reading");
    }
}

/// A cut inside the index (after the header) is an error, at every byte.
#[test]
fn cut_inside_the_index_is_an_error() {
    let entries = vec![(tgi(1, 1, 1), vec![1; 8]), (tgi(1, 1, 2), vec![2; 8])];
    let file = handmade(&entries, &[]);
    for cut in 96..96 + 40 {
        assert!(DBPF::read(&mut Cursor::new(&file[..cut])).is_err(), "{cut}");
    }
}

// ---------------------------------------------------------------------------------------------
// Bogus headers
// ---------------------------------------------------------------------------------------------

/// An index count of u32::MAX is refused before any entry table is allocated.
#[test]
fn index_count_u32_max_is_refused() {
    let mut file = header(1, 0, u32::MAX, 96, 0);
    file.extend_from_slice(&[0; 64]);
    let err = DBPF::read(&mut Cursor::new(&file)).err().expect("refused");
    assert_eq!(err.kind(), ErrorKind::InvalidData);
}

/// The count check is exact: a table of count * 20 bytes equal to the file length passes the guard
/// (and then fails reading the entries that run past the end); one entry more is refused outright.
#[test]
fn index_count_guard_boundary() {
    let len = 120;
    let mut file = header(1, 0, (len / 20) as u32, 96, 20);
    file.resize(len, 0);
    let err = DBPF::read(&mut Cursor::new(&file)).err().expect("entries run past the end");
    assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
    file[36..40].copy_from_slice(&((len / 20 + 1) as u32).to_le_bytes());
    assert_eq!(DBPF::read(&mut Cursor::new(&file)).err().unwrap().kind(), ErrorKind::InvalidData);
}

/// Index offsets past the end, at the very end, and near u32::MAX.
#[test]
fn index_offset_bounds() {
    for offset in [97u32, 1000, 0x7FFF_FFFF, 0xFFFF_FFF0, u32::MAX] {
        let file = header(1, 0, 1, offset, 20);
        assert!(DBPF::read(&mut Cursor::new(&file)).is_err(), "{offset:#x}");
    }
    // An empty index sitting exactly at the end of the file is a valid empty archive.
    let file = header(1, 0, 0, 96, 0);
    let d = DBPF::read(&mut Cursor::new(&file)).unwrap();
    assert_eq!(d.entry_count(), 0);
    assert_eq!(d.compressed_entry_count(), 0);
}

/// An entry whose offset + size wraps past 2^32 is rejected without reading or allocating.
#[test]
fn entry_range_that_wraps_u32_is_rejected() {
    let file = handmade(&[], &[(tgi(1, 2, 3), 0xFFFF_FFF0, 0x20), (tgi(1, 2, 4), 50, u32::MAX)]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    for e in &d.entries {
        assert_eq!(d.read_entry(&mut c, e).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(d.read_entry_raw(&mut c, e).is_err());
    }
}

/// Two index entries pointing at the same bytes both read them.
#[test]
fn overlapping_records_read_the_shared_bytes() {
    let entries = vec![(tgi(1, 1, 1), b"0123456789".to_vec())];
    let file = handmade(&entries, &[(tgi(1, 1, 2), 96 + 2 * 20 + 2, 4)]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    assert_eq!(d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 1)).unwrap()).unwrap(), b"0123456789");
    assert_eq!(d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 2)).unwrap()).unwrap(), b"2345");
}

/// A key listed twice keeps both entries; lookups answer the later one.
#[test]
fn duplicate_keys_keep_both_entries_and_answer_the_last() {
    let t = tgi(5, 5, 5);
    let file = handmade(&[(t, b"first".to_vec()), (t, b"second".to_vec())], &[]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    assert_eq!(d.entry_count(), 2);
    assert_eq!(d.read_entry(&mut c, d.get_entry(&t).unwrap()).unwrap(), b"second");
    assert_eq!(d.read_entry(&mut c, &d.entries[0]).unwrap(), b"first");
}

/// The strict reader does not police version numbers: any major/minor reads and is reported.
#[test]
fn version_numbers_are_reported_not_enforced() {
    for (major, minor) in [(0, 0), (1, 1), (2, 0), (u32::MAX, u32::MAX)] {
        let mut file = header(major, minor, 0, 96, 0);
        file[24..28].copy_from_slice(&0x1234u32.to_le_bytes());
        file[28..32].copy_from_slice(&0x5678u32.to_le_bytes());
        let d = DBPF::read(&mut Cursor::new(&file)).unwrap();
        assert_eq!((d.header.major_version, d.header.minor_version), (major, minor));
        assert_eq!((d.header.date_created, d.header.date_modified), (0x1234, 0x5678));
        assert_eq!(d.header.index_major_version, 7);
    }
}

/// Zero-byte records read back empty, at any offset inside the file (even offset 0).
#[test]
fn zero_byte_records_read_empty() {
    let file = handmade(&[(tgi(1, 1, 1), Vec::new())], &[(tgi(1, 1, 2), 0, 0), (tgi(1, 1, 3), 116, 0)]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    for e in &d.entries {
        assert_eq!(d.read_entry(&mut c, e).unwrap(), Vec::<u8>::new());
    }
}

/// Wrong magic (and every one-byte corruption of it) is refused.
#[test]
fn bad_magic_is_refused() {
    let good = header(1, 0, 0, 96, 0);
    for i in 0..4 {
        let mut bad = good.clone();
        bad[i] ^= 0x20;
        let err = DBPF::read(&mut Cursor::new(&bad)).err().expect("refused");
        assert_eq!(err.kind(), ErrorKind::InvalidData);
    }
}

/// The offset-0 magic probe reads at most four bytes and treats short files as "not a DBPF".
#[test]
fn magic_probe_handles_short_and_foreign_files() {
    for short in [&b""[..], &b"D"[..], &b"DB"[..], &b"DBP"[..]] {
        assert!(!has_dbpf_magic_at_start(&mut Cursor::new(short)).unwrap());
    }
    assert!(has_dbpf_magic_at_start(&mut Cursor::new(b"DBPF")).unwrap());
    assert!(!has_dbpf_magic_at_start(&mut Cursor::new(b"xDBPF")).unwrap());
    let mut c = Cursor::new(b"DBPFjunk".to_vec());
    c.seek(SeekFrom::Start(6)).unwrap();
    assert!(has_dbpf_magic_at_start(&mut c).unwrap(), "the probe rewinds to offset 0");
}

/// Plugin file names: known extensions in any case; no extension or other extensions are not plugins.
#[test]
fn plugin_file_names() {
    for yes in ["a.dat", "b.SC4Lot", "c.sc4desc", "d.SC4MODEL", "City.sc4", "dir.x/z.DAT"] {
        assert!(is_plugin_file_name(std::path::Path::new(yes)), "{yes}");
    }
    for no in ["a.dll", ".DS_Store", "README", "a.dat.bak", "x.sc4lotx", "dat"] {
        assert!(!is_plugin_file_name(std::path::Path::new(no)), "{no}");
    }
}

// ---------------------------------------------------------------------------------------------
// DIR record and compressed entries
// ---------------------------------------------------------------------------------------------

/// A DIR record whose range runs past the end of the file fails the whole archive cleanly.
#[test]
fn dir_record_past_the_end_fails_the_archive() {
    let file = handmade(&[(tgi(1, 1, 1), b"abc".to_vec())], &[(DIR, 10_000, 16)]);
    let err = DBPF::read(&mut Cursor::new(&file)).err().expect("refused");
    assert_eq!(err.kind(), ErrorKind::InvalidData);
}

/// A DIR body that is not a multiple of 16 bytes reads its whole entries and ignores the tail;
/// keys that are not in the index are ignored.
#[test]
fn dir_record_tail_and_unknown_keys_are_ignored() {
    let payload = stored_compressed(&refpack::compress(&compressible(200), false));
    let mut dir = dir_body(&[(tgi(1, 1, 1), 200), (tgi(9, 9, 9), 77)]);
    dir.extend_from_slice(&[1, 2, 3, 4, 5]);
    let file = handmade(&[(tgi(1, 1, 1), payload), (DIR, dir)], &[]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    assert_eq!(d.compressed_entry_count(), 1);
    let e = d.get_entry(&tgi(1, 1, 1)).unwrap();
    assert_eq!(e.decompressed_size, Some(200));
    assert_eq!(d.read_entry(&mut c, e).unwrap(), compressible(200));
    assert!(d.get_entry(&tgi(9, 9, 9)).is_none());
}

/// An entry the DIR marks compressed whose bytes are not a RefPack stream (too short, or no magic)
/// comes back raw, as the game's reader does.
#[test]
fn dir_marked_entries_without_refpack_come_back_raw() {
    let short = b"12345678".to_vec();
    let no_magic = b"\x10\0\0\0ABCDEFGHIJKL".to_vec();
    let dir = dir_body(&[(tgi(1, 1, 1), 99), (tgi(1, 1, 2), 99)]);
    let file = handmade(&[(tgi(1, 1, 1), short.clone()), (tgi(1, 1, 2), no_magic.clone()), (DIR, dir)], &[]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    assert_eq!(d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 1)).unwrap()).unwrap(), short);
    assert_eq!(d.read_entry(&mut c, d.get_entry(&tgi(1, 1, 2)).unwrap()).unwrap(), no_magic);
}

/// Damaged compressed payloads (truncated streams, back-references before the start, a giant
/// declared size over a tiny body) are clean InvalidData errors, never a zero-padded 16 MiB result.
#[test]
fn damaged_compressed_entries_are_invalid_data() {
    let good = refpack::compress(&compressible(400), false);
    let truncated = good[..good.len() / 2].to_vec();
    // 10 FB, size 16, a 2-byte copy command reaching 1 byte back into an empty output.
    let bad_backref = vec![0x10, 0xFB, 0, 0, 16, 0x00, 0x00, 0xFC];
    // Declares 0xFFFFFF bytes, then stops after 4 literals.
    let bomb = vec![0x10, 0xFB, 0xFF, 0xFF, 0xFF, 0xE0, b'a', b'b', b'c', b'd', 0xFC];
    let streams = [truncated, bad_backref, bomb];
    let mut entries = Vec::new();
    let mut dir = Vec::new();
    for (i, s) in streams.iter().enumerate() {
        let t = tgi(2, 2, i as u32);
        entries.push((t, stored_compressed(s)));
        dir.push((t, 1));
    }
    entries.push((DIR, dir_body(&dir)));
    let file = handmade(&entries, &[]);
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    for i in 0..streams.len() {
        let e = d.get_entry(&tgi(2, 2, i as u32)).unwrap();
        assert_eq!(d.read_entry(&mut c, e).unwrap_err().kind(), ErrorKind::InvalidData, "stream {i}");
    }
}

/// Random mutations of a valid compressed archive never panic: the index reads or fails, and each
/// entry decompresses or fails.
#[test]
fn mutated_archives_never_panic() {
    let file = archive(&sample_records(), true);
    let mut rng = Rng(0xDB9F_0001);
    for _ in 0..1500 {
        let mut m = file.clone();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(m.len());
            m[at] = rng.next().to_le_bytes()[0];
        }
        if rng.below(4) == 0 {
            m.truncate(rng.below(m.len() + 1));
        }
        let _ = read_everything(&m);
    }
}

// ---------------------------------------------------------------------------------------------
// RefPack / QFS coder
// ---------------------------------------------------------------------------------------------

/// Hand-built stream: 10 FB header for `size`, then the given command bytes.
fn stream(size: usize, body: &[u8]) -> Vec<u8> {
    let mut s = vec![0x10, 0xFB, (size >> 16) as u8, (size >> 8) as u8, size as u8];
    s.extend_from_slice(body);
    s
}

/// Literal-only blocks of every legal length (4..=112 in steps of 4) plus a stop code carrying 0..=3
/// trailing literals.
#[test]
fn literal_opcodes_of_every_length_decode() {
    for count in (4..=112).step_by(4) {
        for trailing in 0..=3usize {
            let lits: Vec<u8> = (0..count + trailing).map(|i| (i * 7) as u8).collect();
            let mut body = vec![0xE0 | ((count - 4) / 4) as u8];
            body.extend_from_slice(&lits[..count]);
            body.push(0xFC | trailing as u8);
            body.extend_from_slice(&lits[count..]);
            let out = refpack::decompress(&stream(count + trailing, &body)).unwrap();
            assert_eq!(out, lits, "count {count} trailing {trailing}");
        }
    }
}

/// The 2-byte copy command over every length (3..=10), at offsets 1 and 1024 (its maximum).
#[test]
fn short_copy_opcode_lengths_and_offsets() {
    let seed: Vec<u8> = (0..1024u32).map(|i| (i * 31 + 7) as u8).collect();
    for length in 3..=10usize {
        for offset in [1usize, 2, 1024] {
            let mut body = literal_blocks(&seed);
            let o = offset - 1;
            body.push((((o >> 3) & 0x60) | ((length - 3) << 2)) as u8);
            body.push((o & 0xFF) as u8);
            body.push(0xFC);
            let mut expect = seed.clone();
            for _ in 0..length {
                expect.push(expect[expect.len() - offset]);
            }
            let out = refpack::decompress(&stream(expect.len(), &body)).unwrap();
            assert_eq!(out, expect, "len {length} offset {offset}");
        }
    }
}

/// Emits `seed` as literal blocks (multiples of 4 up to 112) and returns the command bytes.
fn literal_blocks(seed: &[u8]) -> Vec<u8> {
    assert_eq!(seed.len() % 4, 0);
    let mut body = Vec::new();
    for chunk in seed.chunks(112) {
        body.push(0xE0 | ((chunk.len() - 4) / 4) as u8);
        body.extend_from_slice(chunk);
    }
    body
}

/// The 3-byte copy command over its whole length range (4..=67) and its offset bounds (1, 16384).
#[test]
fn medium_copy_opcode_lengths_and_offsets() {
    let seed: Vec<u8> = (0..16384u32).map(|i| (i ^ (i >> 7)) as u8).collect();
    for length in [4usize, 5, 33, 66, 67] {
        for offset in [1usize, 300, 16384] {
            let mut body = literal_blocks(&seed);
            let o = offset - 1;
            body.extend_from_slice(&[0x80 | (length - 4) as u8, (o >> 8) as u8, (o & 0xFF) as u8, 0xFC]);
            let mut expect = seed.clone();
            for _ in 0..length {
                expect.push(expect[expect.len() - offset]);
            }
            assert_eq!(refpack::decompress(&stream(expect.len(), &body)).unwrap(), expect, "{length}/{offset}");
        }
    }
}

/// The 4-byte copy command over its length bounds (5, 1028) and offset bounds (1, 131072), with
/// 0..=3 literals carried in the command.
#[test]
fn long_copy_opcode_lengths_offsets_and_carried_literals() {
    let seed: Vec<u8> = (0..131072u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    for (length, offset, lits) in [(5usize, 1usize, 0usize), (1028, 131072, 3), (700, 70000, 1), (260, 16385, 2)] {
        let mut body = literal_blocks(&seed);
        let o = offset - 1;
        let l = length - 5;
        body.push(0xC0 | (((o >> 16) & 1) << 4) as u8 | (((l >> 8) & 3) << 2) as u8 | lits as u8);
        body.extend_from_slice(&[(o >> 8) as u8, o as u8, l as u8]);
        let carried = [0xA1u8, 0xA2, 0xA3];
        body.extend_from_slice(&carried[..lits]);
        body.push(0xFC);
        let mut expect = seed.clone();
        expect.extend_from_slice(&carried[..lits]);
        for _ in 0..length {
            expect.push(expect[expect.len() - offset]);
        }
        assert_eq!(refpack::decompress(&stream(expect.len(), &body)).unwrap(), expect, "{length}/{offset}/{lits}");
    }
}

/// A back-reference that reaches before the start of the output, for each copy command form, is
/// InvalidData from the strict decoder. The game-tolerant one writes a zero for each byte that lies
/// before the start and copies normally once the source is inside the output.
#[test]
fn back_references_before_the_start_are_rejected() {
    let lit = [0xE0u8, 1, 2, 3, 4];
    let commands: [&[u8]; 3] = [&[0x00, 0x04], &[0x80, 0x00, 0x04], &[0xC0, 0x00, 0x04, 0x00]];
    for cmd in commands {
        let mut body = lit.to_vec();
        body.extend_from_slice(cmd);
        body.push(0xFC);
        let s = stream(64, &body);
        assert_eq!(refpack::decompress(&s), Err(RefPackError::InvalidData), "{cmd:x?}");
        let tolerant = refpack::decompress_like_game(&s).unwrap();
        assert_eq!(tolerant.len(), 64);
        assert_eq!(&tolerant[..7], &[1, 2, 3, 4, 0, 1, 2], "{cmd:x?}");
    }
}

/// A stream that produces more than it declares is OutputOverflow, for literals and copies alike.
#[test]
fn output_beyond_the_declared_size_overflows() {
    assert_eq!(refpack::decompress(&stream(3, &[0xE0, 1, 2, 3, 4, 0xFC])), Err(RefPackError::OutputOverflow));
    assert_eq!(
        refpack::decompress(&stream(6, &[0xE0, 1, 2, 3, 4, 0x04, 0x00, 0xFC])),
        Err(RefPackError::OutputOverflow)
    );
    // Short output is also refused by the strict decoder, padded by the tolerant one.
    assert_eq!(refpack::decompress(&stream(9, &[0xE0, 1, 2, 3, 4, 0xFC])), Err(RefPackError::OutputOverflow));
    assert_eq!(
        refpack::decompress_like_game(&stream(9, &[0xE0, 1, 2, 3, 4, 0xFC])).unwrap(),
        [1, 2, 3, 4, 0, 0, 0, 0, 0]
    );
}

/// Headers: bad magic, too short, the 11 FB form and the tolerant decoder's 16 MiB ceiling.
#[test]
fn header_forms_and_limits() {
    assert_eq!(refpack::decompress(&[]), Err(RefPackError::InvalidMagic));
    assert_eq!(refpack::decompress(&[0x10, 0xFB, 0, 0]), Err(RefPackError::InvalidMagic));
    assert_eq!(refpack::decompress(&[0x10, 0xFA, 0, 0, 0, 0xFC]), Err(RefPackError::InvalidMagic));
    assert!(!refpack::is_compressed(b"\x10\xFB\0\0"));
    assert!(refpack::is_compressed(b"\x10\xFB\0\0\0"));
    assert_eq!(refpack::decompressed_size(&stream(0x0A0B0C, &[])), Some(0x0A0B0C));
    // 11 FB: a second size field, then the declared size, commands at 8.
    let eleven = [0x11, 0xFB, 0, 0, 0, 0, 0, 4, 0xE0, 9, 8, 7, 6, 0xFC];
    assert!(refpack::is_compressed(&eleven));
    assert_eq!(refpack::decompress(&eleven).unwrap(), [9, 8, 7, 6]);
    // The largest size a 3-byte field can declare sits just under the tolerant decoder's 16 MiB
    // ceiling: both header forms accept it and zero-fill the missing body.
    let at_limit = stream(0xFF_FFFF, &[0xFC]);
    assert_eq!(refpack::decompress_like_game(&at_limit).map(|v| v.len()), Some(0xFF_FFFF));
    let eleven_big = [0x11, 0xFB, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFC];
    assert_eq!(refpack::decompress_like_game(&eleven_big).map(|v| v.len()), Some(0xFF_FFFF));
    // An empty stream with a stop code round trips as empty.
    assert_eq!(refpack::decompress(&stream(0, &[0xFC])).unwrap(), Vec::<u8>::new());
    // A command stream that simply runs out is InvalidData.
    assert_eq!(refpack::decompress(&stream(4, &[])), Err(RefPackError::InvalidData));
}

/// Every prefix of a real compressed stream decodes or fails cleanly with the strict decoder; the
/// tolerant decoder always returns exactly the declared length.
#[test]
fn every_prefix_of_a_compressed_stream_is_handled() {
    let data = compressible(2000);
    let s = refpack::compress(&data, false);
    for cut in 0..s.len() {
        let strict = refpack::decompress(&s[..cut]);
        assert!(strict.is_err(), "a {cut}-byte prefix must not decode to the full data");
        if cut >= 5 {
            assert_eq!(refpack::decompress_like_game(&s[..cut]).map(|v| v.len()), Some(data.len()));
        }
    }
    assert_eq!(refpack::decompress(&s).unwrap(), data);
}

/// Round trips across sizes that cross every literal/copy boundary, in both encoder modes.
#[test]
fn compress_round_trips_across_sizes_and_modes() {
    let mut rng = Rng(0x5EED_0042);
    for n in (0..=260).chain([511, 512, 1023, 1024, 1025, 4096, 16_385, 70_000]) {
        let noisy = rng.bytes(n);
        let mut mixed = compressible(n);
        for i in (0..n).step_by(37) {
            mixed[i] = rng.next() as u8;
        }
        for data in [&noisy, &mixed] {
            for quick in [false, true] {
                let s = refpack::compress(data, quick);
                assert_eq!(refpack::decompressed_size(&s), Some(n));
                assert_eq!(&refpack::decompress(&s).unwrap(), data, "n {n} quick {quick}");
                assert_eq!(&refpack::decompress_like_game(&s).unwrap(), data);
            }
        }
    }
}

/// Long repeats far apart (over 16 KiB and 64 KiB back) force the 4-byte copy command and round trip.
#[test]
fn far_repeats_round_trip() {
    let mut rng = Rng(0xFA12);
    let block = rng.bytes(3000);
    let mut data = block.clone();
    data.extend(rng.bytes(20_000));
    data.extend_from_slice(&block);
    data.extend(rng.bytes(80_000));
    data.extend_from_slice(&block);
    let s = refpack::compress(&data, false);
    assert!(s.len() < data.len());
    assert_eq!(refpack::decompress(&s).unwrap(), data);
}

/// Random mutations of compressed streams never panic in either decoder; the tolerant one keeps the
/// declared length whenever the header survives.
#[test]
fn mutated_streams_never_panic() {
    let mut rng = Rng(0x0BAD_F00D);
    let base = refpack::compress(&compressible(3000), false);
    for _ in 0..3000 {
        let mut s = base.clone();
        for _ in 0..1 + rng.below(8) {
            let at = 5 + rng.below(s.len() - 5);
            s[at] = rng.next() as u8;
        }
        if rng.below(3) == 0 {
            s.truncate(5 + rng.below(s.len() - 4));
        }
        let _ = refpack::decompress(&s);
        assert_eq!(refpack::decompress_like_game(&s).map(|v| v.len()), Some(3000));
    }
    // Pure garbage after a valid header.
    for n in 0..200 {
        let mut s = stream(rng.below(5000), &rng.bytes(n));
        let _ = refpack::decompress(&s);
        let _ = refpack::decompress_like_game(&s);
        s[0] = 0x11;
        let _ = refpack::decompress(&s);
    }
}

/// The compressor component refuses a destination too small for its output instead of overrunning.
#[test]
fn compressor_component_bounds() {
    let c = FastCompression3::new();
    let data = compressible(1000);
    let max = c.get_max_length_required_for_compressed_data(data.len() as u32) as usize;
    let mut dst = vec![0u8; max];
    let mut n = 0;
    assert!(c.compress_data(&data, &mut dst, &mut n));
    let packed = dst[..n as usize].to_vec();
    assert_eq!(c.get_length_of_compressed_data(&packed), n);
    assert_eq!(c.get_length_of_decompressed_data(&packed), 1000);
    assert!(c.validate_compressed_data(&packed, n));

    let mut tiny = [0u8; 8];
    let mut m = 99;
    assert!(!c.compress_data(&data, &mut tiny, &mut m));
    assert_eq!(m, 0);

    let mut out = vec![0u8; 1000];
    let mut got = 0;
    assert!(c.decompress_data(&packed, &mut out, &mut got));
    assert_eq!((got, &out[..]), (1000, &data[..]));
    // Room for less than the output: nothing is written and the call fails.
    let mut short = vec![0u8; 999];
    assert!(!c.decompress_data(&packed, &mut short, &mut got));
    assert_eq!(got, 0);
    assert!(short.iter().all(|&b| b == 0));
    // A corrupt body fails; an empty declared output succeeds with nothing.
    let mut corrupt = packed.clone();
    corrupt.truncate(12);
    assert!(!c.decompress_data(&corrupt, &mut out, &mut got));
    assert!(c.decompress_data(&[0, 0, 0, 0, 0x10, 0xFB, 0, 0, 0, 0xFC], &mut out, &mut got));
    assert_eq!(got, 0);
    // Too short to hold even a header.
    assert!(c.decompress_data(&[1, 2], &mut out, &mut got));
    // Max length arithmetic wraps in u32 like the original.
    assert_eq!(c.get_max_length_required_for_compressed_data(u32::MAX), u32::MAX.wrapping_mul(15) / 10 + 1024);
}

/// Header validation: length floor, magic, the 11 FB short form and the 16 MiB limits.
#[test]
fn compressor_validation_rules() {
    let c = FastCompression3::new();
    let mk = |total: u32, magic: [u8; 2], size: [u8; 3]| {
        let mut v = total.to_le_bytes().to_vec();
        v.extend_from_slice(&magic);
        v.extend_from_slice(&size);
        v.extend_from_slice(&[0, 0, 0, 0, 0]);
        v
    };
    let ok = mk(12, [0x10, 0xFB], [0, 0, 5]);
    assert!(c.validate_compressed_data(&ok, 12));
    assert!(!c.validate_compressed_data(&ok, 6), "n below 7");
    assert!(!c.validate_compressed_data(&ok[..6], 12), "buffer below 7");
    assert!(!c.validate_compressed_data(&mk(12, [0x10, 0xFA], [0, 0, 5]), 12));
    assert!(c.validate_compressed_data(&mk(12, [0x11, 0xFB], [0, 0, 5]), 12));
    assert!(!c.validate_compressed_data(&mk(12, [0x11, 0xFB], [0, 0, 5])[..11], 11), "11 FB needs 12 bytes");
    assert!(!c.validate_compressed_data(&mk(0x100_0001, [0x10, 0xFB], [0, 0, 5]), 12));
    assert!(c.validate_compressed_data(&mk(0x100_0000, [0x10, 0xFB], [0xFF, 0xFF, 0xFF]), 12));
    let mut version = framework::string::EngineString::new();
    c.get_compression_version_string(&mut version);
    // The stored constant's four bytes are 30 2E 39 30.
    assert_eq!(version.as_str(), "0.90");
}

// ---------------------------------------------------------------------------------------------
// Writer cycles
// ---------------------------------------------------------------------------------------------

/// Reads every non-DIR record of a finished file into a sorted list.
fn contents(file: &[u8]) -> Vec<(TGI, Vec<u8>)> {
    let mut c = Cursor::new(file);
    let d = DBPF::read(&mut c).unwrap();
    let mut v: Vec<_> =
        d.entries.iter().filter(|e| e.tgi != DIR).map(|e| (e.tgi, d.read_entry(&mut c, e).unwrap())).collect();
    v.sort_by_key(|(t, _)| *t);
    v
}

/// Create, modify (shrink and grow), delete, flush, reload through `from_dbpf`, write more, flush
/// again: the final file holds exactly the expected records, compressed ones included.
#[test]
fn create_modify_delete_reload_cycle() {
    let mut expected = std::collections::BTreeMap::new();
    let mut cur = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.enable_compression_by_type(0x1000, true);
    for i in 0..12u32 {
        let t = tgi(0x1000 + (i % 2), 1, i);
        let data = if i % 3 == 0 { compressible(100 + i as usize * 50) } else { Rng(i + 1).bytes(60 + i as usize) };
        w.write_record(&mut cur, t, &data).unwrap();
        expected.insert(t, data);
    }
    // Rewrite one smaller and one larger, delete two.
    for (t, data) in [(tgi(0x1000, 1, 0), b"tiny".to_vec()), (tgi(0x1001, 1, 1), compressible(5000))] {
        w.write_record(&mut cur, t, &data).unwrap();
        expected.insert(t, data);
    }
    for t in [tgi(0x1000, 1, 2), tgi(0x1001, 1, 3)] {
        assert!(w.delete_record(&t));
        expected.remove(&t);
    }
    assert!(!w.delete_record(&tgi(0x1000, 1, 2)), "a second delete finds nothing");
    w.flush(&mut cur).unwrap();
    let file = cur.into_inner();
    assert_eq!(contents(&file), expected.clone().into_iter().collect::<Vec<_>>());

    // Reload and keep editing the same file.
    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    let mut cur = Cursor::new(file);
    let mut w = DBPFWriter::from_dbpf(&dbpf, &mut cur).unwrap();
    assert_eq!(w.entry_count(), expected.len() + 1, "the DIR record is tracked so it can be released");
    w.enable_compression_all(true);
    for i in 100..105u32 {
        let t = tgi(0x2000, 2, i);
        let data = compressible(300 + i as usize);
        w.write_record(&mut cur, t, &data).unwrap();
        expected.insert(t, data);
    }
    assert!(w.delete_record(&tgi(0x1000, 1, 4)));
    expected.remove(&tgi(0x1000, 1, 4));
    w.flush(&mut cur).unwrap();
    let file = cur.into_inner();
    assert_eq!(contents(&file), expected.into_iter().collect::<Vec<_>>());
    let d = DBPF::read(&mut Cursor::new(&file)).unwrap();
    assert!(d.compressed_entry_count() >= 5);
}

/// A freed hole is reused by a record that fits, so the file does not grow; with hole reuse off it
/// grows instead.
#[test]
fn holes_are_reused_only_when_allowed() {
    for (flags, reuses) in [(3u32, true), (0u32, false)] {
        let mut cur = Cursor::new(Vec::new());
        let mut w = DBPFWriter::new();
        w.set_hole_use_flags(flags);
        w.write_record(&mut cur, tgi(1, 1, 1), &[7; 500]).unwrap();
        w.write_record(&mut cur, tgi(1, 1, 2), &[8; 10]).unwrap();
        let end = cur.get_ref().len();
        assert!(w.delete_record(&tgi(1, 1, 1)));
        assert_eq!((w.hole_count(), w.free_space_total()), (1, 500));
        w.write_record(&mut cur, tgi(1, 1, 3), &[9; 400]).unwrap();
        assert_eq!(cur.get_ref().len() == end, reuses, "flags {flags}");
        if reuses {
            assert_eq!((w.hole_count(), w.free_space_total()), (1, 100), "the remainder stays free");
        }
        w.flush(&mut cur).unwrap();
        let back = contents(&cur.into_inner());
        assert_eq!(back, vec![(tgi(1, 1, 2), vec![8; 10]), (tgi(1, 1, 3), vec![9; 400])]);
    }
}

/// Compression selection: by type, by group, all; turning a rule off stores the record raw; data
/// that does not shrink under the 0.8 ratio is stored raw; records under 50 bytes never compress.
#[test]
fn compression_rules() {
    type Setup = fn(&mut DBPFWriter);
    let big = compressible(2000);
    let cases: [(Setup, TGI, Vec<u8>, bool); 6] = [
        (|w| w.enable_compression_by_type(0x33, true), tgi(0x33, 0, 1), big.clone(), true),
        (|w| w.enable_compression_by_group(0x44, true), tgi(0x01, 0x44, 1), big.clone(), true),
        (|w| w.enable_compression_all(true), tgi(0x01, 0x01, 1), big.clone(), true),
        (
            |w| {
                w.enable_compression_by_type(0x33, true);
                w.enable_compression_by_type(0x33, false);
                w.enable_compression_by_group(0x44, true);
                w.enable_compression_by_group(0x44, false);
            },
            tgi(0x33, 0x44, 1),
            big.clone(),
            false,
        ),
        (|w| w.enable_compression_all(true), tgi(0x01, 0x01, 2), compressible(49), false),
        (|w| w.enable_compression_all(true), tgi(0x01, 0x01, 3), Rng(3).bytes(2000), false),
    ];
    for (i, (setup, t, data, compressed)) in cases.iter().enumerate() {
        let mut w = DBPFWriter::new();
        setup(&mut w);
        let mut cur = Cursor::new(Vec::new());
        w.write_record(&mut cur, *t, data).unwrap();
        w.flush(&mut cur).unwrap();
        let file = cur.into_inner();
        let mut c = Cursor::new(&file);
        let d = DBPF::read(&mut c).unwrap();
        let e = d.get_entry(t).unwrap();
        assert_eq!(e.compressed, *compressed, "case {i}");
        assert_eq!(&d.read_entry(&mut c, e).unwrap(), data, "case {i}");
        if *compressed {
            assert_eq!(e.decompressed_size, Some(data.len() as u32));
            assert!(e.size < data.len() as u32);
        }
    }
}

/// An empty record is indexed at offset 0 with size 0 and reads back empty; replacing it with data
/// gives the data.
#[test]
fn empty_records_are_indexed_without_space() {
    let mut cur = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.write_record(&mut cur, tgi(1, 1, 1), &[]).unwrap();
    assert!(w.has_record(&tgi(1, 1, 1)));
    w.flush(&mut cur).unwrap();
    let file = cur.into_inner();
    let mut c = Cursor::new(&file);
    let d = DBPF::read(&mut c).unwrap();
    let e = d.get_entry(&tgi(1, 1, 1)).unwrap();
    assert_eq!((e.offset, e.size), (0, 0));
    assert!(d.read_entry(&mut c, e).unwrap().is_empty());
}

/// The user version lands in header bytes 12..20; the index major version stays 7.
#[test]
fn user_version_and_header_fields() {
    let mut cur = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.set_user_version(3, 9);
    w.flush(&mut cur).unwrap();
    let file = cur.into_inner();
    assert_eq!(&file[12..20], &[3, 0, 0, 0, 9, 0, 0, 0]);
    assert_eq!(&file[32..36], &7u32.to_le_bytes());
    assert_eq!(&file[4..12], &[1, 0, 0, 0, 0, 0, 0, 0]);
}

/// A file too short for the 96-byte header cannot be reopened for writing.
#[test]
fn from_dbpf_needs_the_whole_header() {
    let file = header(1, 0, 0, 48, 0);
    let dbpf = DBPF::read(&mut Cursor::new(&file[..48])).unwrap();
    assert!(DBPFWriter::from_dbpf(&dbpf, &mut Cursor::new(&file[..60])).is_err());
}

/// Rewrites the hole fields of a finished file to point at a hole table appended at its end.
fn with_hole_table(mut file: Vec<u8>, count: u32, holes: &[(u32, u32)]) -> Vec<u8> {
    let at = file.len() as u32;
    for (offset, size) in holes {
        file.extend_from_slice(&offset.to_le_bytes());
        file.extend_from_slice(&size.to_le_bytes());
    }
    file[48..52].copy_from_slice(&count.to_le_bytes());
    file[52..56].copy_from_slice(&at.to_le_bytes());
    file[56..60].copy_from_slice(&(count.wrapping_mul(8)).to_le_bytes());
    file
}

/// A hole count far larger than the file is refused before any table is allocated.
#[test]
fn hole_table_larger_than_the_file_is_refused() {
    for count in [u32::MAX, 0x2000_0000, 1000] {
        let file = with_hole_table(archive(&sample_records(), false), count, &[(200, 8)]);
        let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
        let err = DBPFWriter::from_dbpf(&dbpf, &mut Cursor::new(file)).err().expect("refused");
        assert!(matches!(err.kind(), ErrorKind::InvalidData | ErrorKind::UnexpectedEof), "{count:#x}: {err}");
    }
}

/// Reloads `base` with a one-entry hole table, writes one record and flushes; returns the writer's
/// hole count right after loading and the finished file.
fn reload_with_hole(base: &[u8], hole: (u32, u32), t: TGI, data: &[u8]) -> (usize, Vec<u8>) {
    let file = with_hole_table(base.to_vec(), 1, &[hole]);
    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    let mut cur = Cursor::new(file);
    let mut w = DBPFWriter::from_dbpf(&dbpf, &mut cur).unwrap();
    let loaded_holes = w.hole_count();
    w.write_record(&mut cur, t, data).unwrap();
    w.flush(&mut cur).unwrap();
    (loaded_holes, cur.into_inner())
}

/// A corrupt hole entry that lies (partly) past the end of the file, here near 4 GiB where
/// splitting it would overflow `offset + size`, is dropped on load: the next record is appended
/// inside the file and every record reads back.
#[test]
fn hole_entries_past_the_end_are_dropped() {
    let records = sample_records();
    let base = archive(&records, false);
    for hole in [(0xFFFF_FF00u32, 0x1000u32), (base.len() as u32 - 8, 0x400)] {
        let data = Rng(hole.0).bytes(0x200);
        let (loaded, out) = reload_with_hole(&base, hole, tgi(0xABC, 1, 1), &data);
        assert_eq!(loaded, 0, "hole {hole:x?} is not handed out");
        assert!(out.len() < 1 << 20, "hole {hole:x?}: the file stays small ({} bytes)", out.len());
        let mut expect = records.clone();
        expect.push((tgi(0xABC, 1, 1), data));
        expect.sort_by_key(|(t, _)| *t);
        assert_eq!(contents(&out), expect, "hole {hole:x?}");
    }
}

/// A corrupt hole entry over the 96-byte header is dropped on load: a record placed there would be
/// overwritten by the header when the file is flushed.
#[test]
fn hole_entries_over_the_header_are_dropped() {
    let records = sample_records();
    let base = archive(&records, false);
    for hole in [(0x10u32, 0x40u32), (0, 0x60), (0x5F, 0x100)] {
        let data = Rng(0x77).bytes(0x30);
        let (loaded, out) = reload_with_hole(&base, hole, tgi(0xABC, 1, 2), &data);
        assert_eq!(loaded, 0, "hole {hole:x?} is not handed out");
        let mut expect = records.clone();
        expect.push((tgi(0xABC, 1, 2), data));
        expect.sort_by_key(|(t, _)| *t);
        assert_eq!(contents(&out), expect, "hole {hole:x?}");
    }
}

/// A valid hole table round trips: holes written by one session are reused by the next.
#[test]
fn hole_table_survives_a_reload() {
    let mut cur = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.write_record(&mut cur, tgi(1, 1, 1), &[1; 300]).unwrap();
    w.write_record(&mut cur, tgi(1, 1, 2), &[2; 300]).unwrap();
    w.flush(&mut cur).unwrap();
    assert!(w.delete_record(&tgi(1, 1, 1)));
    w.flush(&mut cur).unwrap();
    let file = cur.into_inner();
    let holes_before = u32::from_le_bytes(file[48..52].try_into().unwrap());
    assert!(holes_before >= 1);
    let dbpf = DBPF::read(&mut Cursor::new(&file)).unwrap();
    let len = file.len();
    let mut cur = Cursor::new(file);
    let mut w = DBPFWriter::from_dbpf(&dbpf, &mut cur).unwrap();
    assert!(w.hole_count() >= 1);
    w.write_record(&mut cur, tgi(1, 1, 3), &[3; 200]).unwrap();
    assert_eq!(cur.get_ref().len(), len, "the reloaded hole takes the record");
    w.flush(&mut cur).unwrap();
    assert_eq!(contents(&cur.into_inner()), vec![(tgi(1, 1, 2), vec![2; 300]), (tgi(1, 1, 3), vec![3; 200])]);
}

/// A writer error surfaces as an io::Error (a sink that refuses writes).
#[test]
fn write_errors_propagate() {
    struct Refuse;
    impl Write for Refuse {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Refuse {
        fn seek(&mut self, _: SeekFrom) -> std::io::Result<u64> {
            Ok(0)
        }
    }
    let mut w = DBPFWriter::new();
    assert!(w.write_record(&mut Refuse, tgi(1, 1, 1), b"data").is_err());
    assert!(w.flush(&mut Refuse).is_err());
}

// ---------------------------------------------------------------------------------------------
// Serializer and record field readers
// ---------------------------------------------------------------------------------------------

/// Lengths taken from data can be anything: skipping or reading usize::MAX bytes after the cursor
/// moved is an error, not an arithmetic overflow.
#[test]
fn serializer_huge_lengths_are_errors() {
    let data = [1u8, 2, 3, 4, 5, 6, 7, 8];
    let mut s = PersistSerializer::new(&data);
    s.read_u8().unwrap();
    assert_eq!(s.skip(usize::MAX).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert_eq!(s.read_bytes(usize::MAX).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert_eq!(s.read_bytes(usize::MAX - 1).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert_eq!(s.position(), 1, "a failed read leaves the cursor");
    assert_eq!(s.read_bytes(7).unwrap(), &data[1..]);
    assert!(s.is_empty());
}

/// Array counts taken from data never size an allocation larger than the data can fill.
#[test]
fn serializer_array_counts_are_bounded_by_the_data() {
    let data = [0u8; 12];
    for count in [usize::MAX, usize::MAX / 4, 1 << 40, 4] {
        let mut s = PersistSerializer::new(&data);
        assert!(s.read_u32_array(count).is_err(), "{count}");
        let mut s = PersistSerializer::new(&data);
        assert!(s.read_f32_array(count).is_err(), "{count}");
    }
    let mut s = PersistSerializer::new(&data);
    assert_eq!(s.read_u32_array(3).unwrap(), [0, 0, 0]);
    let mut s = PersistSerializer::new(&data);
    assert_eq!(s.read_f32_array(0).unwrap(), Vec::<f32>::new());
}

/// Every primitive fails cleanly at every truncation and never moves the cursor on failure.
#[test]
fn serializer_primitives_at_every_truncation() {
    let mut w = PersistWriter::with_capacity(64);
    assert!(w.is_empty());
    w.write_bool(true);
    w.write_u8(0xFE);
    w.write_i8(-3);
    w.write_u16(0xBEEF);
    w.write_i16(-1234);
    w.write_u32(0xDEAD_BEEF);
    w.write_i32(-123_456);
    w.write_u64(0x0102_0304_0506_0708);
    w.write_i64(i64::MIN);
    w.write_f32(1.5);
    w.write_f64(-2.25);
    w.write_string("héllo");
    w.write_bytes(&[9, 9]);
    assert_eq!(w.len(), w.as_bytes().len());
    let bytes = w.into_bytes();
    let mut s = PersistSerializer::new(&bytes);
    assert!(s.read_bool().unwrap());
    assert_eq!(s.read_u8().unwrap(), 0xFE);
    assert_eq!(s.read_i8().unwrap(), -3);
    assert_eq!(s.read_u16().unwrap(), 0xBEEF);
    assert_eq!(s.read_i16().unwrap(), -1234);
    assert_eq!(s.read_u32().unwrap(), 0xDEAD_BEEF);
    assert_eq!(s.read_i32().unwrap(), -123_456);
    assert_eq!(s.read_u64().unwrap(), 0x0102_0304_0506_0708);
    assert_eq!(s.read_i64().unwrap(), i64::MIN);
    assert_eq!(s.read_f32().unwrap(), 1.5);
    assert_eq!(s.read_f64().unwrap(), -2.25);
    assert_eq!(s.read_string().unwrap(), "héllo");
    assert_eq!(s.read_bytes(2).unwrap(), &[9, 9]);
    assert_eq!(s.remaining(), 0);

    type Reader = fn(&mut PersistSerializer) -> bool;
    let readers: [(usize, Reader); 9] = [
        (2, |s| s.read_u16().is_ok()),
        (2, |s| s.read_i16().is_ok()),
        (4, |s| s.read_u32().is_ok()),
        (4, |s| s.read_i32().is_ok()),
        (4, |s| s.read_f32().is_ok()),
        (8, |s| s.read_u64().is_ok()),
        (8, |s| s.read_i64().is_ok()),
        (8, |s| s.read_f64().is_ok()),
        (1, |s| s.read_bool().is_ok()),
    ];
    for (width, read) in readers {
        for len in 0..width {
            let data = vec![0xAB; len];
            let mut s = PersistSerializer::new(&data);
            assert!(!read(&mut s), "width {width} len {len}");
            assert_eq!(s.position(), 0);
        }
    }
}

/// Strings: a length prefix that runs past the data is an error; invalid UTF-8 is replaced, not refused.
#[test]
fn serializer_strings() {
    let mut s = PersistSerializer::new(&[0xFF, 0xFF, 0xFF, 0xFF, b'a']);
    assert!(s.read_string().is_err());
    let mut s = PersistSerializer::new(&[2, 0, 0, 0, 0xC3, 0x28]);
    assert_eq!(s.read_string().unwrap(), "\u{FFFD}(");
    let mut s = PersistSerializer::new(&[0, 0, 0, 0]);
    assert_eq!(s.read_string().unwrap(), "");
    assert!(PersistWriter::default().is_empty());
}

/// Record reads with huge lengths after the cursor moved are errors, not overflows.
#[test]
fn record_huge_lengths_are_errors() {
    let mut r = SerialRecord::from_data(vec![1, 2, 3, 4]);
    r.get_u8().unwrap();
    assert_eq!(r.get_bytes(usize::MAX).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert_eq!(r.get_bytes(usize::MAX - 2).unwrap_err().kind(), ErrorKind::UnexpectedEof);
    assert_eq!(r.position(), 1);
    assert_eq!(r.get_bytes(3).unwrap(), [2, 3, 4]);
    assert_eq!(r.remaining(), 0);
}

/// Record seeks: to the end is fine, past it is refused and leaves the cursor.
#[test]
fn record_seek_bounds() {
    let mut r = SerialRecord::from_data(vec![0; 10]);
    assert!(r.seek(10).is_ok());
    assert_eq!(r.remaining(), 0);
    assert!(r.get_u8().is_err());
    assert_eq!(r.seek(11).unwrap_err().kind(), ErrorKind::InvalidInput);
    assert!(r.seek(usize::MAX).is_err());
    assert_eq!(r.position(), 10);
    r.seek(6).unwrap();
    assert_eq!(r.get_u32().unwrap(), 0);
    assert!(r.get_u64().is_err());
}

/// Record string fields: a prefix whose high byte is neither 0 nor 0x10 is text (the record is
/// rewound and taken whole); a missing prefix takes the rest; UTF-16 fields; truncated bodies fail.
#[test]
fn record_string_field_forms() {
    let mut r = SerialRecord::from_data(b"ABCDtail".to_vec());
    assert_eq!(r.get_string_raw().unwrap(), FieldString::Bytes(b"ABCDtail".to_vec()));
    assert_eq!(r.remaining(), 0);

    let mut r = SerialRecord::from_data(vec![b'x', b'y']);
    assert_eq!(r.get_string_raw().unwrap(), FieldString::Bytes(b"xy".to_vec()));

    let mut r = SerialRecord::from_data(vec![2, 0, 0, 0x10, b'h', 0, b'i', 0]);
    assert_eq!(r.get_string().unwrap(), "hi");

    let mut r = SerialRecord::from_data(vec![2, 0, 0, 0x10, b'h', 0, b'i']);
    assert!(r.get_string_raw().is_err(), "a UTF-16 body cut short");

    let mut r = SerialRecord::from_data(vec![4, 0, 0, 0, b'h', 0, b'i', 0]);
    assert_eq!(r.get_string_raw().unwrap(), FieldString::Utf16(vec![u16::from(b'h'), u16::from(b'i')]));

    let mut r = SerialRecord::from_data(vec![9, 0, 0, 0, b'a']);
    assert!(r.get_string().is_err(), "an 8-bit body cut short");

    let mut r = SerialRecord::from_data(vec![0x41, 0x0D, 0x03, 0x00]);
    assert!(r.get_string_raw().is_err(), "200001 characters is over the limit");

    assert_eq!(FieldString::Bytes(vec![0xE9, b'a']).to_string_lossless(), "éa");
    assert_eq!(FieldString::Bytes("ü".as_bytes().to_vec()).to_string_lossless(), "ü");
    assert_eq!(FieldString::Utf16(vec![0xD800]).to_string_lossless(), "\u{FFFD}");
}

/// Every typed accessor round trips and fails at every truncation.
#[test]
fn record_typed_round_trip_and_truncation() {
    let mut w = SerialRecord::new_writer();
    assert!(w.is_empty());
    w.set_i8(-1);
    w.set_i16(-2);
    w.set_i32(-3);
    w.set_i64(-4);
    w.set_f32(0.5);
    w.set_f64(0.25);
    w.set_bool(true);
    w.set_string("abc");
    w.set_bytes(&[7, 7]);
    let bytes = w.into_data();
    let mut r = SerialRecord::from_data(bytes.clone());
    assert_eq!(r.len(), bytes.len());
    assert_eq!(r.get_i8().unwrap(), -1);
    assert_eq!(r.get_i16().unwrap(), -2);
    assert_eq!(r.get_i32().unwrap(), -3);
    assert_eq!(r.get_i64().unwrap(), -4);
    assert_eq!(r.get_f32().unwrap(), 0.5);
    assert_eq!(r.get_f64().unwrap(), 0.25);
    assert!(r.get_bool().unwrap());
    assert_eq!(r.get_string().unwrap(), "abc");
    assert_eq!(r.get_bytes(2).unwrap(), [7, 7]);
    assert_eq!(r.data(), &bytes[..]);
    for len in 0..8 {
        let mut r = SerialRecord::from_data(vec![0; len]);
        assert_eq!(r.get_u64().is_ok(), len >= 8);
        let mut r = SerialRecord::from_data(vec![0; len]);
        assert_eq!(r.get_u32().is_ok(), len >= 4);
        let mut r = SerialRecord::from_data(vec![0; len]);
        assert_eq!(r.get_u16().is_ok(), len >= 2);
    }
}

/// Random field reads over random bytes never panic.
#[test]
fn record_and_serializer_fuzz() {
    let mut rng = Rng(0x00C0_FFEE);
    for _ in 0..2000 {
        let n = rng.below(40);
        let data = rng.bytes(n);
        let mut r = SerialRecord::from_data(data.clone());
        let mut s = PersistSerializer::new(&data);
        for _ in 0..8 {
            let ok = match rng.below(7) {
                0 => r.get_string_raw().is_ok(),
                1 => r.get_bytes(rng.next() as usize).is_ok(),
                2 => r.seek(rng.below(50)).is_ok(),
                3 => s.read_string().is_ok(),
                4 => s.skip(rng.next() as usize).is_ok(),
                5 => s.read_u32_array(rng.next() as usize).is_ok(),
                _ => r.get_u64().is_ok() && s.read_u64().is_ok(),
            };
            assert!(r.position() <= r.len() && s.position() <= data.len(), "{ok}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// File-backed resource index
// ---------------------------------------------------------------------------------------------

/// A fresh scratch directory for one test.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("persist_corpus_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(dir: &std::path::Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

/// Later archives win for shared keys; lookups, info and reads follow the winner; compressed
/// entries come back decompressed; key listings are in TGI order.
#[test]
fn multi_archive_precedence_and_reads() {
    let dir = scratch("precedence");
    let shared = tgi(0x10, 1, 1);
    let a = write_file(
        &dir,
        "a.dat",
        &archive(&[(shared, b"from a".to_vec()), (tgi(0x20, 2, 2), b"a only".to_vec())], false),
    );
    let b = write_file(
        &dir,
        "b.dat",
        &archive(&[(shared, compressible(500)), (tgi(0x10, 3, 0), b"b only".to_vec())], true),
    );
    let mut m = PersistResourceManager::new();
    m.load_archive_from_path(&a).unwrap();
    m.load_archive_from_path(&b).unwrap();
    // The compressed archive's DIR record is indexed like any other key.
    assert_eq!((m.archive_count(), m.total_resources()), (2, 4));
    assert_eq!(m.get_resource(&shared).unwrap(), compressible(500));
    let info = m.get_resource_info(&shared).unwrap();
    assert_eq!(info.archive_path, b);
    assert!(info.compressed);
    assert_eq!(info.decompressed_size, Some(500));
    assert_eq!(m.get_resource(&tgi(0x20, 2, 2)).unwrap(), b"a only");
    let keys: Vec<_> = m.keys().copied().collect();
    assert_eq!(keys, vec![tgi(0x10, 1, 1), tgi(0x10, 3, 0), tgi(0x20, 2, 2), DIR]);
    assert_eq!(m.keys_by_type(0x10).count(), 2);
    assert_eq!(m.keys_by_group(2).copied().collect::<Vec<_>>(), vec![tgi(0x20, 2, 2)]);
    assert!(m.find_resource(&shared));
    assert!(!m.find_resource(&tgi(0x99, 0, 0)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Front registration overrides every earlier archive too (the last registration wins either way).
#[test]
fn front_registration_overrides() {
    let t = tgi(1, 2, 3);
    let older = DBPF::read(&mut Cursor::new(archive(&[(t, b"old".to_vec())], false))).unwrap();
    let newer = DBPF::read(&mut Cursor::new(archive(&[(t, b"new".to_vec())], false))).unwrap();
    let mut m = PersistResourceManager::default();
    m.register_archive(PathBuf::from("old.dat"), older);
    m.register_archive_front(PathBuf::from("new.dat"), newer);
    assert_eq!(m.get_resource_info(&t).unwrap().archive_path, PathBuf::from("new.dat"));
}

/// Errors propagate: a missing key is NotFound, a vanished archive file is an I/O error, a corrupt
/// or missing file does not register anything.
#[test]
fn resource_errors_propagate() {
    let dir = scratch("errors");
    let t = tgi(7, 7, 7);
    let path = write_file(&dir, "x.dat", &archive(&[(t, b"payload".to_vec())], false));
    let mut m = PersistResourceManager::new();
    m.load_archive_from_path(&path).unwrap();
    assert_eq!(m.get_resource(&tgi(8, 8, 8)).unwrap_err().kind(), ErrorKind::NotFound);
    assert!(m.get_resource_info(&tgi(8, 8, 8)).is_none());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(m.get_resource(&t).unwrap_err().kind(), ErrorKind::NotFound);

    let full = archive(&[(t, b"payload".to_vec())], false);
    let cut = write_file(&dir, "cut.dat", &full[..full.len() - 3]);
    let mut m = PersistResourceManager::new();
    assert!(m.load_archive_from_path(&cut).is_err());
    assert!(m.load_archive_from_path(&dir.join("missing.dat")).is_err());
    assert_eq!((m.archive_count(), m.total_resources()), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Plugin loading skips foreign extensions and non-DBPF files, and stops at a corrupt DBPF.
#[test]
fn plugin_batch_loading() {
    let dir = scratch("plugins");
    let good = write_file(&dir, "good.dat", &archive(&[(tgi(1, 1, 1), b"x".to_vec())], false));
    let text = write_file(&dir, "notes.txt", b"DBPF but not a plugin name");
    let foreign = write_file(&dir, "image.SC4Lot", b"PNG\x89 not a dbpf");
    let mut m = PersistResourceManager::new();
    assert_eq!(m.load_plugins([&text, &foreign, &good]).unwrap(), 1);
    let corrupt = write_file(&dir, "corrupt.sc4desc", &header(1, 0, 50, 96, 1000));
    let after = write_file(&dir, "after.dat", &archive(&[(tgi(2, 2, 2), b"y".to_vec())], false));
    let mut m = PersistResourceManager::new();
    assert!(m.load_plugins([&good, &corrupt, &after]).is_err());
    assert_eq!(m.archive_count(), 1, "loading stopped at the corrupt plugin");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The key filter and key list helpers.
#[test]
fn key_filter_and_list() {
    let f = ResourceKeyFilterByType::new(0x42);
    assert!(f.is_key_included(&tgi(0x42, 9, 9)));
    assert!(!f.is_key_included(&tgi(0x43, 9, 9)));
    let mut l = ResourceKeyList::default();
    assert!(l.is_empty());
    l.insert(tgi(1, 1, 1));
    l.insert(tgi(1, 1, 1));
    l.insert(tgi(2, 2, 2));
    assert_eq!(l.len(), 2, "duplicates are kept once");
    assert!(l.contains(&tgi(2, 2, 2)));
    assert!(l.remove(&tgi(1, 1, 1)));
    assert!(!l.remove(&tgi(1, 1, 1)));
    assert_eq!(l.iter().copied().collect::<Vec<_>>(), vec![tgi(2, 2, 2)]);
    assert!(ResourceKeyList::new().is_empty());
}
