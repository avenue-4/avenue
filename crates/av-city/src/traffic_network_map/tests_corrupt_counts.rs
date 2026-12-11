//! A save whose counts or indices are corrupt is rejected instead of aborting the process.

use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (0x1234_5678, 0x2, 0x3);

fn load(bytes: Vec<u8>) -> (bool, Rc<TrafficNetworkMap>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let map = TrafficNetworkMap::new();
    let ok = seg.read(&*map, KEY.0, KEY.1, KEY.2);
    (ok, map)
}

fn header(version: u16, n_tiles: u32) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    b.extend(n_tiles.to_le_bytes());
    b
}

/// Behaviour: a cell table length of 0xFFFFFFFF fails the read without allocating. Why: the count comes straight from the file and a bounded table is the only sane size.
#[test]
fn huge_cell_table_count_is_rejected() {
    let (ok, map) = load(header(3, u32::MAX));
    assert!(!ok);
    assert!(map.tiles.borrow().is_none());
}

/// Behaviour: a tile record whose cell index lies outside the table fails the read. Why: the index is used to address the table and an out-of-range one cannot belong to any cell.
#[test]
fn tile_index_outside_table_is_rejected() {
    let mut b = header(3, 4);
    b.extend(1u32.to_le_bytes()); // one tile record
    b.extend(9u32.to_le_bytes()); // cell 9 of 4
    let (ok, _) = load(b);
    assert!(!ok);
}

/// Behaviour: a truncated stream with a huge tile record count ends at the first failed read. Why: the loop must not run billions of times over an exhausted stream.
#[test]
fn huge_tile_record_count_on_truncated_stream_is_rejected() {
    let mut b = header(3, 4);
    b.extend(u32::MAX.to_le_bytes());
    let (ok, _) = load(b);
    assert!(!ok);
}
