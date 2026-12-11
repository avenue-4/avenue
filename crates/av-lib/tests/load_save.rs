//! Behaviour of the auto load/save streams and records in `load_save` over an in-memory save segment: the version
//! prefix, when the record is committed, missing and truncated records, absent segments, and the object readers and
//! writers refusing plain (non-segment) streams.

use std::rc::Rc;

use av_iface::{IStream, OStream, OccupantInterface, PersistDBSegment};
use av_lib::load_save::*;
use av_testkit::ram::RamSegment;

use crate::mem_stream::MemStream;

const T: u32 = 0x1234_5678;
const G: u32 = 0x2;
const I: u32 = 0x3;

fn persist(seg: &Rc<RamSegment>) -> Rc<dyn PersistDBSegment> {
    seg.segment()
}

/// The save stream writes the version as the record's first two bytes, then whatever the caller writes; the record
/// only exists once the stream is dropped (closed).
#[test]
fn save_stream_writes_the_version_and_commits_on_drop() {
    let seg = RamSegment::new();
    {
        let s = AutoSaveStream::new(Some(&persist(&seg)), T, G, I, 0x0304);
        assert!(s.is_open());
        assert_eq!(s.version, 0x0304);
        s.output_stream.as_ref().unwrap().set_uint32(0xaabb_ccdd);
        assert_eq!(seg.record(T, G, I), None, "nothing is stored before the stream is closed");
    }
    assert_eq!(seg.record(T, G, I), Some(vec![0x04, 0x03, 0xdd, 0xcc, 0xbb, 0xaa]));
}

/// The load stream reads the version and leaves the stream on the first byte after it.
#[test]
fn load_stream_reads_the_version_then_the_payload() {
    let seg = RamSegment::new();
    {
        let s = AutoSaveStream::new(Some(&persist(&seg)), T, G, I, 9);
        s.output_stream.as_ref().unwrap().set_sint32(-5);
    }
    let l = AutoLoadStream::new(Some(&persist(&seg)), T, G, I);
    assert!(l.is_open());
    assert_eq!(l.version, 9);
    let is = l.stream.clone().unwrap();
    let mut v = 0i32;
    assert!(is.get_sint32(&mut v));
    assert_eq!(v, -5);
    let mut extra = 0u8;
    assert!(!is.get_uint8(&mut extra), "the record ends after the payload");
}

/// A missing record leaves the load stream closed with the constructor's version 0xffff.
#[test]
fn load_stream_on_a_missing_record_is_closed() {
    let seg = RamSegment::new();
    let l = AutoLoadStream::new(Some(&persist(&seg)), T, G, I);
    assert!(!l.is_open());
    assert!(l.stream.is_none() && l.segment.is_none());
    assert_eq!(l.version, 0xffff);
}

/// A record too short for its version (empty or one byte) is closed again: the stream and segment are dropped and
/// the version keeps 0xffff.
#[test]
fn load_stream_on_a_record_without_a_version_is_closed() {
    for bytes in [vec![], vec![7u8]] {
        let seg = RamSegment::new();
        seg.set_record(T, G, I, bytes.clone());
        let l = AutoLoadStream::new(Some(&persist(&seg)), T, G, I);
        assert!(!l.is_open(), "{bytes:?}");
        assert!(l.stream.is_none() && l.segment.is_none());
        assert_eq!(l.version, 0xffff);
    }
}

/// Without a segment nothing opens and both streams keep version 0xffff, even when a save version is given.
#[test]
fn streams_without_a_segment_stay_closed() {
    let l = AutoLoadStream::new(None, T, G, I);
    assert!(!l.is_open());
    assert_eq!(l.version, 0xffff);
    let s = AutoSaveStream::new(None, T, G, I, 5);
    assert!(!s.is_open());
    assert_eq!(s.version, 0xffff);

    let mut l = AutoLoadStream::default();
    assert!(!l.open_stream(None, T, G, I));
    let mut s = AutoSaveStream::default();
    assert!(!s.open_stream(None, T, G, I, 5));
    assert_eq!(s.version, 0, "the version is only stored once a stream opens");
}

/// The save record stores the requested version before checking the segment; without one it stays closed. The load
/// record without a segment is closed too.
#[test]
fn records_without_a_segment() {
    let mut s = AutoSaveRecord::default();
    assert!(!s.open_record(None, T, G, I, 7));
    assert_eq!(s.version, 7);
    assert!(!s.is_open());
    s.close();
    assert!(!s.is_open());

    let mut l = AutoLoadRecord { version: 0xffff, ..AutoLoadRecord::default() };
    assert!(!l.open_record(None, T, G, I));
    assert!(!l.is_open());
    assert_eq!(l.version, 0xffff);
}

/// Saving twice to the same key replaces the record, and reloading sees the newest version.
#[test]
fn a_second_save_replaces_the_record() {
    let seg = RamSegment::new();
    drop(AutoSaveStream::new(Some(&persist(&seg)), T, G, I, 1));
    drop(AutoSaveStream::new(Some(&persist(&seg)), T, G, I, 2));
    assert_eq!(seg.record(T, G, I), Some(vec![2, 0]));
    assert_eq!(AutoLoadStream::new(Some(&persist(&seg)), T, G, I).version, 2);
}

/// Records are keyed by type, group and instance: a different instance is a different record.
#[test]
fn records_are_keyed_by_the_full_key() {
    let seg = RamSegment::new();
    drop(AutoSaveStream::new(Some(&persist(&seg)), T, G, I, 1));
    assert!(AutoLoadStream::new(Some(&persist(&seg)), T, G, I).is_open());
    assert!(!AutoLoadStream::new(Some(&persist(&seg)), T, G, I + 1).is_open());
    assert!(!AutoLoadStream::new(Some(&persist(&seg)), T + 1, G, I).is_open());
}

/// Object reads and writes need a segment stream: a plain stream is refused without consuming or writing anything.
#[test]
fn object_io_refuses_plain_streams() {
    let s = MemStream::with_bytes(&[1, 2, 3, 4]);
    let is: &dyn IStream = &s;
    let r = read_serializable::<dyn OccupantInterface>(is, false);
    assert!(matches!(r, Err(SaveError::NotSegmentStream)));
    assert_eq!(s.remaining(), 4);

    let out = MemStream::new();
    let os: &dyn OStream = &out;
    assert!(!write_serializable_rc::<dyn OccupantInterface>(os, None));
    assert!(out.bytes().is_empty());
}
