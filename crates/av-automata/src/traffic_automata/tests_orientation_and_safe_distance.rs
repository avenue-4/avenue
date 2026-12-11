use super::*;

/// Rounds the density by subtracting the constant `0x4b400000` from its bit pattern, adding one only when that result equals the product exactly. The rounded value is then compared unsigned against the count.
#[test]
fn r_o0_02_intersection_density_rounding() {
    // v = 3.0 exactly: (-0.5 + 3) + 1.5*2^23 rounds to even 2^23*1.5 + 2 -> lo = 2, hi = 3 == v.
    assert!(intersection_density_allows(f64::from(0.3f32) / f64::from(0.3f32), 0.3, 3));
    // v = 2.5: lo = 2 (2.0 rounds to even), hi = 3 != 2.5 -> 2.
    assert!(!intersection_density_allows(1.0, 0.25, 3));
    assert!(intersection_density_allows(1.0, 0.25, 2));
}
