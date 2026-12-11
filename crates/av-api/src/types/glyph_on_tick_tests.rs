//! With a one-entry queue and the second-chance flag set, the walk only clears the flag and never calls Release on fake objects.
//! Cases B and C overflow the float-to-integer conversion to 0x80000000, so the walk runs.
use super::*;

#[test]
fn cvttss2si_matches_x86() {
    assert_eq!(cvttss2si(2147483648.0), i32::MIN);
    assert_eq!(cvttss2si(f32::NAN), i32::MIN);
    assert_eq!(cvttss2si(-2147483648.0), i32::MIN);
    assert_eq!(cvttss2si(-1.9), -1);
    assert_eq!(cvttss2si(2147483520.0), 2147483520);
}
