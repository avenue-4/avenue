//! Covers the aircraft base: its construction defaults, the world clamp, the save versions, and the x86-style float helpers the port keeps for bit-exact results.
use super::*;
use crate::automata_leaves::SC4AirplaneCom;

fn clip(p: [f32; 3]) -> [f32; 3] {
    let mut v = Vector3 { x: p[0], y: p[1], z: p[2] };
    Aircraft::clip_to_world_with(&mut v, 5000.0, 4096.0 + 1000.0, 2048.0 + 1000.0);
    [v.x, v.y, v.z]
}

/// Behaviour: a new aircraft has the aircraft occupant type and the 0x10 flag. Why: the constructor sets the type 0x480e6151 and ORs 0x10 into the occupant flags.
#[test]
fn new_aircraft_has_the_aircraft_occupant_type_and_flag() {
    let a = SC4AirplaneCom::new();
    let ac = a.aircraft();
    assert_eq!(ac.automaton.occ.get_type(), 0x480e_6151);
    assert_eq!(ac.automaton.occ.get_flags() & 0x10, 0x10);
}

/// Behaviour: a new aircraft starts with dispatch efficiency 1.0 and not in player drive. Why: the constructor stores 1.0 in the first extra field and zero in the second.
#[test]
fn new_aircraft_extra_fields_have_their_defaults() {
    let a = SC4AirplaneCom::new();
    assert_eq!(a.aircraft().dispatch_efficiency.get(), 1.0);
    assert_eq!(a.aircraft().in_player_drive_state.get(), 0);
}

/// Behaviour: the aircraft's class id is 0xc96e75dc. Why: the original returns -915507748 from its class-id getter and answers that id in its interface query.
#[test]
fn aircraft_class_id() {
    let a = SC4AirplaneCom::new();
    assert_eq!(a.aircraft().get_gzclsid(), 0xc96e_75dc);
    assert_eq!(CLSID_AIRCRAFT, 0xc96e_75dc);
}

/// Behaviour: a point inside the world is not moved. Why: the clamp only changes coordinates beyond the limits.
#[test]
fn clip_inside_the_world_is_unchanged() {
    assert_eq!(clip([100.0, 200.0, 300.0]), [100.0, 200.0, 300.0]);
}

/// Behaviour: x and z stop at minus 1000 on the low side. Why: the original clamps both to -1000.
#[test]
fn clip_low_side_of_x_and_z() {
    assert_eq!(clip([-5000.0, 10.0, -1001.0]), [-1000.0, 10.0, -1000.0]);
    assert_eq!(clip([-1000.0, 10.0, -1000.0]), [-1000.0, 10.0, -1000.0]);
}

/// Behaviour: x and z stop at the city size plus 1000 on the high side. Why: the original adds 1000 to the city's size in x and in z.
#[test]
fn clip_high_side_of_x_and_z() {
    assert_eq!(clip([9999.0, 10.0, 9999.0]), [5096.0, 10.0, 3048.0]);
    assert_eq!(clip([5096.0, 10.0, 3048.0]), [5096.0, 10.0, 3048.0]);
}

/// Behaviour: height cannot go below zero. Why: the original clamps y at zero from below.
#[test]
fn clip_height_floor_is_zero() {
    assert_eq!(clip([0.0, -50.0, 0.0])[1], 0.0);
    assert_eq!(clip([0.0, 0.0, 0.0])[1], 0.0);
}

/// Behaviour: height stops at the limit passed in (the terrain's maximum plus 1000). Why: the original clamps y to the terrain's maximum height plus 1000.
#[test]
fn clip_height_ceiling() {
    assert_eq!(clip([0.0, 8000.0, 0.0])[1], 5000.0);
    assert_eq!(clip([0.0, 5000.0, 0.0])[1], 5000.0);
}

/// Behaviour: the aircraft writes version 1 first. Why: the original writes a 16-bit 1 before the automaton data.
#[test]
fn aircraft_save_starts_with_version_one_after_the_airplane_version() {
    let a = SC4AirplaneCom::new();
    let seg = av_testkit::RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let rec = seg.record(1, 2, 3).expect("record");
    assert_eq!(u16::from_le_bytes([rec[0], rec[1]]), 1, "airplane version");
    assert_eq!(u16::from_le_bytes([rec[2], rec[3]]), 1, "aircraft version");
}

/// Behaviour: a minimum x86 default NaN comes out of an invalid multiply, while NaN operands pass through. Why: the original runs SSE code, whose invalid operations return the default NaN with the sign bit set.
#[test]
fn mulss_gives_the_x86_default_nan_for_invalid_products() {
    assert_eq!(mulss(f32::INFINITY, 0.0).to_bits(), 0xffc0_0000);
    assert_eq!(mulss(2.0, 3.0), 6.0);
    // The payload must survive both with opaque operands and with constants the compiler may fold
    // (Rust leaves the payload of an arithmetic NaN unspecified).
    let q = std::hint::black_box(f32::from_bits(0x7fc0_1234));
    assert_eq!(mulss(q, std::hint::black_box(2.0)).to_bits(), 0x7fc0_1234);
    assert_eq!(mulss(f32::from_bits(0x7fc0_1234), 2.0).to_bits(), 0x7fc0_1234);
}

/// Behaviour: the airplane float helpers return a NaN operand's payload with the quiet bit set, the first operand winning, whether or not the compiler can see the values. Why: SSE arithmetic propagates NaN operands that way.
#[test]
fn airplane_float_helpers_keep_nan_payloads() {
    use crate::airplane::{addss, divss, mulss, sqrtss, subss};
    use std::hint::black_box;

    const QUIET: f32 = f32::from_bits(0x7fc0_1234);
    const SIGNALING: f32 = f32::from_bits(0xff80_5678);
    const QUIETED: u32 = 0xffc0_5678;

    for op in [mulss, addss, subss, divss] {
        assert_eq!(op(black_box(QUIET), black_box(2.0)).to_bits(), 0x7fc0_1234);
        assert_eq!(op(black_box(2.0), black_box(SIGNALING)).to_bits(), QUIETED);
        assert_eq!(op(black_box(QUIET), black_box(SIGNALING)).to_bits(), 0x7fc0_1234);
        assert_eq!(op(black_box(SIGNALING), black_box(QUIET)).to_bits(), QUIETED);
    }
    // Direct calls on constants, which the compiler is free to fold.
    assert_eq!(mulss(QUIET, 2.0).to_bits(), 0x7fc0_1234);
    assert_eq!(addss(2.0, SIGNALING).to_bits(), QUIETED);
    assert_eq!(subss(QUIET, SIGNALING).to_bits(), 0x7fc0_1234);
    assert_eq!(divss(SIGNALING, QUIET).to_bits(), QUIETED);
    assert_eq!(sqrtss(QUIET).to_bits(), 0x7fc0_1234);
    assert_eq!(sqrtss(black_box(SIGNALING)).to_bits(), QUIETED);
}

/// Behaviour: infinity minus infinity and infinity plus minus infinity give the default NaN. Why: SSE add and subtract of opposite infinities are invalid operations.
#[test]
fn addss_and_subss_give_the_x86_default_nan_for_invalid_sums() {
    assert_eq!(addss(f32::INFINITY, f32::NEG_INFINITY).to_bits(), 0xffc0_0000);
    assert_eq!(subss(f32::INFINITY, f32::INFINITY).to_bits(), 0xffc0_0000);
    assert_eq!(addss(1.5, 2.0), 3.5);
    assert_eq!(subss(1.5, 2.0), -0.5);
}

/// Behaviour: zero over zero gives the default NaN, and a normal division is exact. Why: the SSE divide of zero by zero is invalid.
#[test]
fn divss_zero_over_zero_is_the_default_nan() {
    assert_eq!(divss(0.0, 0.0).to_bits(), 0xffc0_0000);
    assert_eq!(divss(1.0, 4.0), 0.25);
    assert_eq!(divss(1.0, 0.0), f32::INFINITY);
}

/// Behaviour: the square root of a negative number gives the default NaN. Why: the SSE square root of a negative value is invalid.
#[test]
fn sqrtss_of_a_negative_is_the_default_nan() {
    assert_eq!(sqrtss(-1.0).to_bits(), 0xffc0_0000);
    assert_eq!(sqrtss(9.0), 3.0);
}

/// Behaviour: the minimum returns the second operand when the first is not smaller, including for NaN. Why: the SSE minimum instruction returns the source operand unless dst < src.
#[test]
fn minss_returns_the_source_unless_the_first_is_smaller() {
    assert_eq!(minss(1.0, 2.0), 1.0);
    assert_eq!(minss(2.0, 1.0), 1.0);
    assert_eq!(minss(f32::NAN, 1.0), 1.0);
    assert!(minss(1.0, f32::NAN).is_nan());
}
