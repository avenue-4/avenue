//! Tests for level cells: updating them from terrain, updating lighting, removing levelling, the display grid flag, the lighting update rectangle, water glare status, and water surface colour.
use super::*;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The lighting normal is (0, 1, 0), an upward-facing vector. It is encoded as `4575657221408423936` (bit pattern `0x3f80000000000000`, which is 1.0 in the high word) with the trailing component set to 0.
/// The `level x z h` command arguments are parsed with `atoi`/`atof`.
#[test]
fn r_o0_20c_original_values() {
    let bits = 4_575_657_221_408_423_936u64;
    assert_eq!(f32::from_bits(bits.trunc::<u32>()), 0.0);
    assert_eq!(f32::from_bits((bits >> 32) as u32), 1.0);
    assert_eq!(c_atoi("  -12abc"), -12);
    assert_eq!(c_atoi("+7"), 7);
    assert_eq!(c_atoi("x"), 0);
    assert_eq!(c_atoi("99999999999"), 99_999_999_999i64.trunc::<i32>());
    assert_eq!(c_atof(" 2.5e1x"), 25.0);
    assert_eq!(c_atof("-.5"), -0.5);
    assert_eq!(c_atof("3e"), 3.0);
    assert_eq!(c_atof("abc"), 0.0);
    assert_eq!(cvttss2si(f32::NAN), i32::MIN);
    assert_eq!(cvttss2si(3.0e9), i32::MIN);
    assert_eq!(cvttss2si(-2.7), -2);
}
