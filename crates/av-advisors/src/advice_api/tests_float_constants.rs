use super::*;

/// `trend_count` rounds in float: above 2^24 the day loses bits.
/// Cases: day 730000, 12 months: 730000 - 359 = 729641; day 16777217 (2^24+1, becomes 2^24 in float), 0 months: `(float)-1`, 16777216 + 1 = 16777217 in float = 16777216.
#[test]
fn count_start_rounds_in_float() {
    assert_eq!(count_start(730_000, 12.0), 729_641);
    assert_eq!(count_start(16_777_217, 0.0), 16_777_216);
    assert_eq!(count_start(100, 2.9), 100 - 59);
    // trend_slope/trend_value: 32-bit integer, no float.
    assert_eq!(months_back(16_777_217, 1.0), 16_777_187);
    assert_eq!(months_back(10, 1.0), 10u32.wrapping_sub(30));
}

/// `cvttsd2si`/`cvttss2si`: NaN and out of range give the x86 "integer indefinite".
#[test]
fn x86_truncation() {
    assert_eq!(cvttsd2si64(f64::NAN), i64::MIN);
    assert_eq!(cvttsd2si64(-1.9), -1);
    assert_eq!(cvttsd2si32(3e9), i32::MIN);
    assert_eq!(cvttss2si64(f32::INFINITY), i64::MIN);
    assert_eq!(slope_scale(1.0), framework::x86_libm::atanf(1.0) * K_SLOPE_SCALE);
}
