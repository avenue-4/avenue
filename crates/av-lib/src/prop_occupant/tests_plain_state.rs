//! The plain-data prop record, the typed read and the byte-identical save round trip.

use super::*;
use av_testkit::{RamSegment, World};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn prop_record_is_send_and_sync_plain_data() {
    assert_send_sync::<PropRecord>();
    assert_send_sync::<PropDateRecord>();
}

/// Behaviour: the record decoded from a saved prop equals what the accessors report, and a second save is byte-identical.
#[test]
fn record_round_trip_matches_accessors_and_bytes() {
    let _w = World::builder().bus().build();
    reset_type_list();
    let a = PropOccupantObject::new();
    a.prop.set_prop_type(0x7a7a);
    a.prop.set_bounding_box(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]);
    a.prop.set_orientation(3);
    a.prop.set_random_chance(10);
    a.prop.set_prop_usage(2);
    a.prop.set_lot_tag(77);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let first = seg.record(1, 2, 3).unwrap();
    let b = PropOccupantObject::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.prop.get_prop_type(), 0x7a7a);
    assert_eq!((b.prop.bbox_min.get(), b.prop.bbox_max.get()), ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]));
    assert_eq!((b.prop.get_orientation(), b.prop.get_random_chance(), b.prop.get_prop_usage()), (3, 10, 2));
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*b, 1, 2, 3));
    assert_eq!(seg2.record(1, 2, 3).unwrap(), first);
}

/// Behaviour: an unknown version, a record cut after the header and a record cut inside the fields all fail without panicking and leave the prop untouched.
#[test]
fn bad_records_report_a_load_error_and_store_nothing() {
    let _w = World::builder().bus().build();
    let seg = RamSegment::new();
    let p = PropOccupantObject::new();
    p.prop.set_orientation(1);
    seg.set_record(1, 2, 3, 7u16.to_le_bytes().to_vec());
    assert!(!seg.read(&*p, 1, 2, 3));
    seg.set_record(1, 2, 3, 6u16.to_le_bytes().to_vec());
    assert!(!seg.read(&*p, 1, 2, 3));
    // A good record cut in half.
    let a = PropOccupantObject::new();
    let full = RamSegment::new();
    assert!(full.write(&*a, 1, 2, 3));
    let bytes = full.record(1, 2, 3).unwrap();
    seg.set_record(1, 2, 3, bytes[..bytes.len() - 3].to_vec());
    assert!(!seg.read(&*p, 1, 2, 3));
    assert_eq!(p.prop.get_orientation(), 1);
}

/// Behaviour: the record decoder returns exactly the fields of the bytes, with the legacy timer bits 15 before version 6, and names a cut record.
#[test]
fn prop_record_decodes_the_documented_layout() {
    let mut b = Vec::new();
    b.extend_from_slice(&0x1234u32.to_le_bytes());
    for f in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&[(-1i8).cast_unsigned(), 4, 20, 30, 1]);
    for v in [365u32, 2, 100, 102] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&[40, 3]);
    b.extend_from_slice(&(-1i32).to_le_bytes());
    let seg = RamSegment::new();
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let read = |bytes: Vec<u8>, ver: u16| {
        seg.set_record(1, 2, 3, bytes);
        let i = av_iface::FakeDBSegmentInterface::open_i_stream(&*seg, &key).unwrap();
        PropRecord::read(&*i.as_istream().unwrap(), ver)
    };
    let old = read(b.clone(), 5).expect("version 5 has no timer bits");
    assert_eq!(old.timer_bits, 15);
    assert_eq!(old.type_tag, 0x1234);
    assert_eq!((old.bbox_min, old.bbox_max), ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]));
    assert_eq!(old.orientation, 0xff);
    assert_eq!(old.date, Some(PropDateRecord { period: 365, duration: 2, start_day: 100, end_day: 102 }));
    assert_eq!((old.random_chance, old.usage, old.lot_tag), (40, 3, -1));
    let mut v6 = b.clone();
    v6.push(9);
    assert_eq!(read(v6, 6).unwrap().timer_bits, 9);
    assert_eq!(read(b, 6), Err(LoadError::StreamError), "version 6 needs the timer byte");
}
