use super::*;

/// The update step's inline floor uses a magic-number rounding trick followed by a truncating float-to-int conversion. It yields floor for exact integers and for halves, and a compare step resolves ties to even.
#[test]
fn magic_floor_is_floor() {
    for v in [-3.5f32, -1.0, -0.25, 0.0, 0.5, 1.0, 2.0, 2.5, 3.0, 7.999, 255.5, 1023.0] {
        assert_eq!(magic_floor(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
    assert_eq!(cvttss2si32(f32::NAN), i32::MIN);
    assert_eq!(cvttss2si32(-1.5), -1);
}
