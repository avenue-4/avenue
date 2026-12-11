//! The decompressed-bytes cache of [`PackedFileSegment`], which holds the bytes read for a record, and the size query, which returns the directory size of a compressed record without decompressing it.

use super::tests_plugin_loading::{key, scratch_dir};
use super::*;

/// The payload of the compressed record: repetitive, so QFS shrinks it.
pub(super) fn payload() -> Vec<u8> {
    (0..4000u32).map(|i| (i % 7) as u8).collect()
}

/// A DBPF 1.0 (7.0 index) with `key(1)` QFS-compressed (4-byte size prefix + stream, as
/// `PackedFileWriter::compress` writes it), `key(2)` plain, and the DIR record listing `key(1)`.
pub(super) fn compressed_dbpf() -> Vec<u8> {
    let u = |n: usize| u32::try_from(n).unwrap();
    let data = payload();
    let stream = framework::refpack::compress(&data, false);
    let mut rec1 = u(stream.len() + 4).to_le_bytes().to_vec();
    rec1.extend_from_slice(&stream);
    let rec2 = vec![0x11u8; 16];
    let k1 = key(1);
    let mut dir = Vec::new();
    for v in [k1.type_id, k1.group_id, k1.instance_id, u(data.len())] {
        dir.extend_from_slice(&v.to_le_bytes());
    }
    let mut body = Vec::new();
    let mut index = Vec::new();
    for (k, r) in [(k1, &rec1), (key(2), &rec2), (DIR_KEY, &dir)] {
        let off = 96 + u(body.len());
        body.extend_from_slice(r);
        for v in [k.type_id, k.group_id, k.instance_id, off, u(r.len())] {
            index.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut h = vec![0u8; 96];
    h[0..4].copy_from_slice(b"DBPF");
    let mut w = |o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
    w(0x04, 1);
    w(0x20, 7);
    w(0x24, 3);
    w(0x28, 96 + u(body.len()));
    w(0x2c, u(index.len()));
    h.extend_from_slice(&body);
    h.extend_from_slice(&index);
    h
}

fn open_segment(tag: &str) -> (Rc<PackedFileSegment>, String) {
    let dir = scratch_dir(tag);
    let path = dir.join("c.dat").to_str().unwrap().to_string();
    std::fs::write(&path, compressed_dbpf()).unwrap();
    let seg = PackedFileSegment::new();
    assert!(seg.init());
    assert!(seg.set_path(&path));
    assert!(seg.open(true, false));
    (seg, path)
}

/// The size of a compressed record is the DIR entry's: no QFS run.
#[test]
fn size_query_does_not_decompress() {
    let (seg, _) = open_segment("size");
    let before = qfs_decompressions();
    assert_eq!(seg.get_record_size(&key(1)), Some(4000));
    let face = AppSegmentFace::new(seg.clone() as SegmentRef);
    let mut n = 77;
    assert_eq!(PDBSegment::read_record(&*face, &key(1), std::ptr::null_mut(), &mut n), 4000);
    assert_eq!(n, 0);
    assert_eq!(qfs_decompressions(), before);
}

/// The second read of a compressed record comes from the cache: same bytes, one QFS run.
#[test]
fn repeated_reads_hit_the_decoded_cache() {
    let (seg, _) = open_segment("hit");
    let before = qfs_decompressions();
    let a = seg.read_record(&key(1)).unwrap();
    let b = seg.read_record(&key(1)).unwrap();
    assert_eq!(a, payload());
    assert_eq!(a, b);
    assert_eq!(qfs_decompressions() - before, 1);
    // A plain record is read as it is (never decompressed, never cached).
    assert_eq!(seg.read_record(&key(2)).unwrap(), vec![0x11u8; 16]);
    assert_eq!(qfs_decompressions() - before, 1);
}

/// Close drops the open's entries, and a reopen decompresses again (it may see a new file).
#[test]
fn close_and_path_writes_invalidate() {
    let (seg, path) = open_segment("inval");
    let before = qfs_decompressions();
    seg.read_record(&key(1)).unwrap();
    assert!(seg.close());
    assert!(seg.open(true, false));
    seg.read_record(&key(1)).unwrap();
    assert_eq!(qfs_decompressions() - before, 2);
    invalidate_decoded_path(&path);
    seg.read_record(&key(1)).unwrap();
    seg.read_record(&key(1)).unwrap();
    assert_eq!(qfs_decompressions() - before, 3);
}

/// The LRU stays under its budget: the oldest entries go first.
#[test]
fn lru_evicts_oldest_past_the_budget() {
    let mut c = DecodedCache::default();
    let id = c.new_open_id("x");
    let big = vec![0u8; DECODED_CACHE_MAX_ENTRY];
    for i in 0..9 {
        c.put(id, &key(i), &big);
    }
    assert!(c.bytes <= DECODED_CACHE_BYTES);
    assert!(c.get(id, &key(0)).is_none());
    assert!(c.get(id, &key(8)).is_some());
    // Too big for one entry: not kept.
    c.put(id, &key(99), &vec![0u8; DECODED_CACHE_MAX_ENTRY + 1]);
    assert!(c.get(id, &key(99)).is_none());
    c.forget_open(id);
    assert_eq!((c.bytes, c.map.len(), c.order.len()), (0, 0, 0));
}
