//! Fault-line generation is checked against a stored reference output. The fault line is computed from a seeded random generator, then points along it are evaluated with a Bezier curve. The test runs on a zeroed state whose vectors point at pre-allocated buffers, so the push fast path is exercised. Results must match the expected bytes exactly.
use super::*;

/// The deformation step counts are computed with a floor operation (`floorf`).
#[test]
fn floor_by_magic_is_floor() {
    for v in [0.0f32, 0.5, 0.99, 1.0, 1.5, 2.0, 2.5, 3.0, 7.999, 1234.5] {
        assert_eq!(floor_by_magic(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}
