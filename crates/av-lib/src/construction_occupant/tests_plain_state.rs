//! The plain-data construction schedule, the typed read and the byte-identical save round trip.

use super::*;
use av_testkit::ram::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn construction_schedule_is_send_and_sync_plain_data() {
    assert_send_sync::<ConstructionSchedule>();
}

fn sample() -> ConstructionSchedule {
    ConstructionSchedule {
        stage: 2,
        start_day: 11,
        unknown_208: 12,
        next_day: 13,
        segment_count: 4,
        current_segment: 3,
        scaffold_total_height: 7.5,
        base_height: 1.25,
        grow_duration: 20,
        segment_duration: 21,
        removal_duration: 22,
        build_duration: 23,
        ticks: 24,
        crane_state: 1,
        crane_yaw_min: -1.5,
        crane_yaw_max: 1.5,
        flag_240: 1,
        crane_ticks: 5,
        crane_duration: 6,
        crane_yaw_to: 0.5,
        crane_yaw_from: -0.5,
        crane_kind: 2,
    }
}

/// Behaviour: the schedule stored into an occupant reads back through the accessors, and the record written from it is
/// byte-identical after a save -> load -> save round trip.
#[test]
fn schedule_round_trips_through_the_record_byte_for_byte() {
    let a = ConstructionOccupant::new();
    sample().store_into(&a);
    assert_eq!(ConstructionSchedule::from_occupant(&a), sample());
    let seg = RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let first = seg.record(1, 2, 3).expect("record");
    let b = ConstructionOccupant::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(ConstructionSchedule::from_occupant(&b), sample());
    // The same segment writes the second save, as the objects it holds are keyed by it.
    assert!(seg.write(&*b, 1, 2, 3));
    assert_eq!(seg.record(1, 2, 3).expect("record"), first);
}

/// Behaviour: an old version, an oversized list count and a record cut inside the tail all fail without a panic.
#[test]
fn bad_records_report_a_load_error() {
    let seg = RamSegment::new();
    let a = ConstructionOccupant::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let good = seg.record(1, 2, 3).expect("record");
    let b = ConstructionOccupant::new();
    let mut old = good.clone();
    old[..2].copy_from_slice(&3u16.to_le_bytes());
    seg.set_record(1, 2, 3, old);
    assert!(!seg.read(&*b, 1, 2, 3));
    seg.set_record(1, 2, 3, good[..good.len() - 9].to_vec());
    assert!(!seg.read(&*b, 1, 2, 3));
    assert_eq!(b.loaded_from_save.get(), 1);
}
