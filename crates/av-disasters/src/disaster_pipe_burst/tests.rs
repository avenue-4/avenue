//! Pure checks of the pipe-burst helpers.
use super::*;

#[test]
fn cvttss2si64_matches_x86() {
    // Mirrors the x86 `cvttss2si` truncating conversion: NaN and values with magnitude of 2^63 or more produce `i64::MIN`.
    assert_eq!(cvttss2si64(f32::NAN), i64::MIN);
    assert_eq!(cvttss2si64(1.0e19), i64::MIN);
    assert_eq!(cvttss2si64(-2.5), -2);
    assert_eq!(cvttss2si64(5.0 * 1_000_000.0f32).trunc::<i32>(), 5_000_000);
}
