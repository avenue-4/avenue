//! The save record of the source: format version, station list and the next free index.
use super::tests_support::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (0x1234_5678, 0, 1);

fn record(s: &Source) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).expect("the record")
}

/// Behaviour: an empty source saves the version, an empty list and the next free index. Why: the original writes a u16 1, the station list (a u32 count here 0) and the highest-index field as a u32.
#[test]
fn empty_source_record_layout() {
    let s = Source::new();
    s.next_dispatch_index.set(7);
    assert_eq!(record(&s), vec![1, 0, 0, 0, 0, 0, 7, 0, 0, 0]);
}

/// Behaviour: a fresh source saves the initial index 1. Why: the constructor sets the highest-index field to 1 and write stores it as is.
#[test]
fn fresh_source_saves_index_one() {
    assert_eq!(record(&Source::new()), vec![1, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
}

/// Behaviour: loading restores the next free index. Why: the original reads the highest-index field after the list.
#[test]
fn round_trip_restores_the_next_index() {
    let a = Source::new();
    a.next_dispatch_index.set(12);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = Source::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.next_dispatch_index.get(), 12);
    assert!(b.stations.borrow().is_empty());
}

/// Behaviour: a station list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_station_count_fails_the_load() {
    let mut rec = 1u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&10_000_000u32.to_le_bytes()); // station count
    rec.extend_from_slice(&7u32.to_le_bytes()); // next index
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    assert!(!seg.read(&*Source::new(), KEY.0, KEY.1, KEY.2));
}

/// Behaviour: a record with a newer format version is refused and nothing is read. Why: the original returns false before it reads the list or the index.
#[test]
fn future_version_is_refused() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, vec![2, 0, 0, 0, 0, 0, 9, 0, 0, 0]);
    let s = Source::new();
    assert!(!seg.read(&*s, KEY.0, KEY.1, KEY.2));
    assert_eq!(s.next_dispatch_index.get(), 1);
}
