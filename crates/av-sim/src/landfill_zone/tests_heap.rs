//! Tests of the garbage heap: how it is saved and loaded, and how much garbage it decays each month.
use super::tests_support::MemStream;
use super::*;

fn heap(garbage: u32) -> GarbageHeap {
    GarbageHeap { x: 0, z: 0, valid: true, full: false, capacity: 100_000, garbage }
}

/// Behaviour: a heap writes version 2, its position, both flags as 16-bit values, then garbage before capacity.
/// Why: the save format of the original writes the field at offset 0x1c (garbage) before the one at 0x18 (capacity).
#[test]
fn write_layout_is_version_position_flags_garbage_capacity() {
    let s = MemStream::default();
    let h = GarbageHeap { x: 7, z: 9, valid: true, full: false, capacity: 500, garbage: 120 };
    assert!(h.write(&s));
    let mut expect = Vec::new();
    expect.extend_from_slice(&2u16.to_le_bytes());
    expect.extend_from_slice(&7u32.to_le_bytes());
    expect.extend_from_slice(&9u32.to_le_bytes());
    expect.extend_from_slice(&1u16.to_le_bytes());
    expect.extend_from_slice(&0u16.to_le_bytes());
    expect.extend_from_slice(&120u32.to_le_bytes());
    expect.extend_from_slice(&500u32.to_le_bytes());
    assert_eq!(s.bytes(), expect);
}

/// Behaviour: a heap that is written and read back keeps every field.
/// Why: saved cities must reload with the same garbage and capacity in every heap.
#[test]
fn write_then_read_round_trips() {
    let src = GarbageHeap { x: 3, z: 4, valid: false, full: true, capacity: 77, garbage: 66 };
    let s = MemStream::default();
    src.write(&s);
    let mut dst = GarbageHeap::default();
    assert!(dst.read(&s));
    assert_eq!(dst, src);
}

/// Behaviour: reading a heap with any version other than 2 fails and leaves the heap untouched.
/// Why: the original returns false straight after the version check, before reading any field.
#[test]
fn read_rejects_other_versions_without_reading_more() {
    for version in [0u16, 1, 3, 0xffff] {
        let s = MemStream::default();
        av_testkit::api::OStream::set_uint16(&s, version);
        av_testkit::api::OStream::set_uint32(&s, 5);
        let mut h = GarbageHeap { garbage: 9, ..Default::default() };
        assert!(!h.read(&s));
        assert_eq!(h.garbage, 9);
        assert_eq!(s.pos.get(), 2);
    }
}

/// Behaviour: reading from an empty stream fails.
/// Why: the version stays 0 when the stream cannot deliver it, which is not 2.
#[test]
fn read_from_empty_stream_fails() {
    let s = MemStream::default();
    let mut h = GarbageHeap::default();
    assert!(!h.read(&s));
}

/// Behaviour: a flag is set only when its stored 16-bit value is exactly 1.
/// Why: the original compares the loaded word with 1, so 0 and 2 both read back as clear.
#[test]
fn read_flags_are_set_only_by_the_value_one() {
    let s = MemStream::default();
    av_testkit::api::OStream::set_uint16(&s, 2);
    av_testkit::api::OStream::set_uint32(&s, 0);
    av_testkit::api::OStream::set_uint32(&s, 0);
    av_testkit::api::OStream::set_uint16(&s, 2);
    av_testkit::api::OStream::set_uint16(&s, 1);
    av_testkit::api::OStream::set_uint32(&s, 0);
    av_testkit::api::OStream::set_uint32(&s, 0);
    let mut h = GarbageHeap { valid: true, ..Default::default() };
    assert!(h.read(&s));
    assert!(!h.valid);
    assert!(h.full);
}

/// Behaviour: a heap without garbage decays nothing.
/// Why: the original returns 0 at once when the garbage count is 0.
#[test]
fn decay_of_empty_heap_is_zero() {
    let mut h = heap(0);
    assert_eq!(h.decay_garbage(), 0);
    assert_eq!(h.garbage, 0);
}

/// Behaviour: a heap loses a tenth of its garbage each month.
/// Why: the decay is garbage times the decay rate (0.1), rounded to the nearest whole unit.
#[test]
fn decay_is_a_tenth_of_the_garbage() {
    let mut h = heap(1000);
    assert_eq!(h.decay_garbage(), 100);
    assert_eq!(h.garbage, 900);
}

/// Behaviour: small heaps still lose one unit per month.
/// Why: when the rounded decay is 0 the original uses 1 instead, so the heap eventually empties.
#[test]
fn decay_is_at_least_one() {
    for garbage in [1u32, 2, 4] {
        let mut h = heap(garbage);
        assert_eq!(h.decay_garbage(), 1, "garbage {garbage}");
        assert_eq!(h.garbage, garbage - 1);
    }
}

/// Behaviour: the decay is rounded to the nearest whole unit, not truncated.
/// Why: the original adds 1.5 * 2^23 to the float to force round-to-nearest; 6 * 0.1 = 0.6 gives 1 and 26 * 0.1 = 2.6 gives 3.
#[test]
fn decay_rounds_to_nearest() {
    let mut h = heap(6);
    assert_eq!(h.decay_garbage(), 1);
    let mut h = heap(26);
    assert_eq!(h.decay_garbage(), 3);
    assert_eq!(h.garbage, 23);
    let mut h = heap(14);
    assert_eq!(h.decay_garbage(), 1);
}

/// Behaviour: a zone's heap never decays more than the monthly maximum.
/// Why: the original clamps the decay to the per-zone monthly cap (3000 by default) before taking it.
#[test]
fn decay_is_capped_per_month() {
    let mut h = heap(100_000);
    assert_eq!(h.decay_garbage(), 3000);
    assert_eq!(h.garbage, 97_000);
}

/// Behaviour: a decay exactly at the cap is taken in full.
/// Why: 30000 * 0.1 is 3000, which equals the cap, so nothing is clamped.
#[test]
fn decay_at_the_cap_is_not_reduced() {
    let mut h = heap(30_000);
    assert_eq!(h.decay_garbage(), 3000);
    assert_eq!(h.garbage, 27_000);
}

/// Behaviour: the largest possible garbage count still decays by the cap and nothing overflows.
/// Why: the original converts the count as an unsigned value and clamps the result with an unsigned compare.
#[test]
fn decay_of_huge_garbage_is_the_cap() {
    let mut h = heap(4_000_000_000);
    assert_eq!(h.decay_garbage(), 3000);
    assert_eq!(h.garbage, 3_999_997_000);
}

/// Behaviour: repeated months shrink the garbage geometrically.
/// Why: each month takes a tenth of what is left, so 1000 becomes 900, 810, 729.
#[test]
fn decay_over_several_months() {
    let mut h = heap(1000);
    let taken: Vec<u32> = (0..3).map(|_| h.decay_garbage()).collect();
    assert_eq!(taken, vec![100, 90, 81]);
    assert_eq!(h.garbage, 729);
}

/// Behaviour: a heap with one unit left decays to empty and then stays empty.
/// Why: the minimum decay of 1 empties it, after which the zero-garbage shortcut returns 0.
#[test]
fn last_unit_decays_then_stops() {
    let mut h = heap(1);
    assert_eq!(h.decay_garbage(), 1);
    assert_eq!(h.decay_garbage(), 0);
    assert_eq!(h.garbage, 0);
}
