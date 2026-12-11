//! The read-only memory map of [`PackedFileSegment`] (implementation plumbing, [`super::mmap`]): the bytes a mapped read returns are the span read's bytes, produced through the record read, and a path a writer opens is never read through a mapping again.

use super::mmap::MmapRegion;
use super::tests_decoded_cache::{compressed_dbpf, payload};
use super::tests_plugin_loading::{key, scratch_dir};
use super::*;
use crate::db_segment::DBSegmentPackedFile;
use av_iface::{EngineString, PersistDBSegment as GameSegment, PersistResourceKey};

fn write_file(tag: &str, bytes: &[u8]) -> String {
    let path = scratch_dir(tag).join("m.dat").to_str().unwrap().to_string();
    std::fs::write(&path, bytes).unwrap();
    path
}

fn open_reader(path: &str) -> Rc<PackedFileSegment> {
    let seg = PackedFileSegment::new();
    assert!(seg.init());
    assert!(seg.set_path(path));
    assert!(seg.open(true, false));
    seg
}

/// A mapped open reads the same bytes as the file reads: the QFS record decompressed, the plain
/// record and the DIR record as they are on disk.
#[test]
fn mapped_reads_match_file_reads() {
    let path = write_file("mmap-same", &compressed_dbpf());
    let mapped = open_reader(&path);
    assert_eq!(is_mapped(&mapped), cfg!(unix));
    let plain = open_reader(&path);
    plain.st().map.borrow_mut().take();
    assert!(!is_mapped(&plain));
    for seg in [&mapped, &plain] {
        assert_eq!(seg.read_record(&key(1)).unwrap(), payload());
        assert_eq!(seg.read_record(&key(2)).unwrap(), vec![0x11u8; 16]);
        assert_eq!(seg.read_record(&key(99)), None);
    }
    let mut f = File::open(&path).unwrap();
    assert_eq!(mapped.read_raw(&mut f, &DIR_KEY), plain.read_raw(&mut f, &DIR_KEY));
    assert!(mapped.close());
    assert!(!is_mapped(&mapped));
}

/// An embedded DBPF (header found by `FindHeaderRecord` past a marker) reads at start + offset
/// from the mapping too.
#[test]
fn embedded_dbpf_reads_at_its_start() {
    let mut bytes = vec![0u8; 40];
    bytes.extend_from_slice(&EMBEDDED_HEADER_MARKER);
    let start = bytes.len();
    let mut dbpf = compressed_dbpf();
    // The index offsets are relative to the DBPF's start (`ReadIndexRecord`, :1327).
    bytes.append(&mut dbpf);
    let path = write_file("mmap-embedded", &bytes);
    let seg = open_reader(&path);
    assert_eq!(seg.st().core.get().start as usize, start);
    assert_eq!(seg.read_record(&key(1)).unwrap(), payload());
    assert_eq!(seg.read_record(&key(2)).unwrap(), vec![0x11u8; 16]);
}

/// A writer opening the path drops the reader's mapping first (it may truncate the file); the
/// reader keeps reading through the file, and a reopen after the write sees the new record
/// without a mapping.
#[test]
fn writer_unmaps_the_path() {
    let path = write_file("mmap-writer", &compressed_dbpf());
    let reader = open_reader(&path);
    assert_eq!(is_mapped(&reader), cfg!(unix));

    let gz = DBSegmentPackedFile::new();
    assert!(GameSegment::init(&*gz));
    assert_eq!(GameSegment::set_path(&*gz, &EngineString::from_str(&path)), 1);
    assert!(GameSegment::open(&*gz, true, true));
    assert!(!is_mapped(&reader));
    assert_eq!(reader.read_record(&key(2)).unwrap(), vec![0x11u8; 16]);

    let k3 = PersistResourceKey { type_id: 0x1234_5678, group_id: 1, instance_id: 3 };
    let mut data = vec![0x5au8; 64];
    assert_eq!(GameSegment::write_record(&*gz, &k3, data.as_mut_ptr().cast::<c_void>(), 64), 1);
    assert_eq!(GameSegment::close(&*gz), 1);

    assert!(reader.close());
    assert!(reader.open(true, false));
    assert!(!is_mapped(&reader));
    assert_eq!(reader.read_record(&key(3)).unwrap(), vec![0x5au8; 64]);
    assert_eq!(reader.read_record(&key(1)).unwrap(), payload());
}

/// Empty and missing files: the open fails cleanly and nothing stays mapped.
#[test]
fn empty_and_missing_files_are_not_mapped() {
    let empty = write_file("mmap-empty", b"");
    assert!(MmapRegion::map(&File::open(&empty).unwrap(), 0).is_none());
    let seg = PackedFileSegment::new();
    assert!(seg.init());
    assert!(seg.set_path(&empty));
    assert!(!seg.open(true, false));
    assert!(!is_mapped(&seg));
    assert_eq!(seg.read_record(&key(1)), None);
    assert!(seg.close());

    let missing = scratch_dir("mmap-missing").join("none.dat");
    let seg = PackedFileSegment::new();
    assert!(seg.init());
    assert!(seg.set_path(missing.to_str().unwrap()));
    assert!(!seg.open(true, false));
    assert!(!is_mapped(&seg));
}

/// A span past the end of the mapping is refused (the read falls back to the file).
#[cfg(unix)]
#[test]
fn spans_outside_the_mapping_are_refused() {
    let path = write_file("mmap-span", &[1, 2, 3, 4]);
    let m = MmapRegion::map(&File::open(&path).unwrap(), 4).unwrap();
    assert_eq!(m.span(1, 3), Some(&[2u8, 3, 4][..]));
    assert_eq!(m.span(2, 3), None);
    assert_eq!(m.span(u64::MAX, 1), None);
}

/// Only the base install's `.dat` files are mapped: plugins, saves and regions can be rewritten in place by a mod manager or a sync tool.
#[test]
fn only_base_install_dat_files_may_be_mapped() {
    assert!(may_map_path("/games/SimCity 4/SimCity_1.dat"));
    assert!(!may_map_path("/games/SimCity 4/Plugins/z_nam.dat"));
    assert!(!may_map_path("/docs/SimCity 4/plugins/sub/a.dat"));
    assert!(!may_map_path("/docs/SimCity 4/Regions/London/City.sc4"));
    assert!(!may_map_path("/docs/SimCity 4/Saves/City.dat"));
}

/// Behaviour: the fallback used where memory maps are not available never maps (even a non-empty file), and a segment
/// that runs on it returns the same record bytes as the mapped read and as the raw file bytes.
/// Why: the non-Unix build only ever takes this path, and it must be exercised on every OS, not just on Windows.
#[test]
fn the_unmapped_fallback_reads_the_same_bytes_as_the_mapped_read() {
    let bytes = compressed_dbpf();
    let path = write_file("mmap-fallback", &bytes);
    let file = File::open(&path).unwrap();
    assert!(super::mmap::unmapped::UnmappedRegion::map(&file, bytes.len() as u64).is_none());

    let mapped = open_reader(&path);
    let fallback = open_reader(&path);
    fallback.st().map.borrow_mut().take();
    assert!(!is_mapped(&fallback));
    for k in [key(1), key(2)] {
        assert_eq!(fallback.read_record(&k), mapped.read_record(&k));
    }
    assert_eq!(fallback.read_record(&key(1)).unwrap(), payload());
    let mut f = File::open(&path).unwrap();
    assert_eq!(fallback.read_raw(&mut f, &DIR_KEY), mapped.read_raw(&mut f, &DIR_KEY));
}
