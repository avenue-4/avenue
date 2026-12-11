use super::*;

/// Checks the floor used when applying the effect, on cases where `round(v - 0.5)` alone is off by one (integers whose predecessor is even, and halves) and on negative values. The expected values come from IEEE rounding rules, not from this code's own output.
#[test]
fn floor_magic_is_floor() {
    for v in [0.0f32, 0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.75, 4.0, -0.25, -1.0, -1.5, 1000.5] {
        assert_eq!(floor_magic(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}
