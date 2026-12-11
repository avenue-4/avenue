use super::*;

/// `GetRatingIn3DegreesFromPercent` splits a percentage into three rating bands using thresholds at 33.3 and 66.6. NaN falls through to the last band.
#[test]
fn r7_o0_07c_rating_thresholds() {
    assert_eq!(rating_in_3_degrees_id(33.29), 0x4a5f_e266);
    assert_eq!(rating_in_3_degrees_id(33.3), 0x0a5f_e260);
    assert_eq!(rating_in_3_degrees_id(66.59), 0x0a5f_e260);
    assert_eq!(rating_in_3_degrees_id(66.6), 0xaa5f_e249);
    assert_eq!(rating_in_3_degrees_id(f32::NAN), 0xaa5f_e249);
}
