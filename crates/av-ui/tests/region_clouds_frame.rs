//! Moves each cloud by `d * dt`, where dt is `(float)(elapsed < 201 ? elapsed : 200) / 1000.0f`: a stall never throws a cloud more than 0.2 s ahead.
use ::av_ui::win_region_clouds::frame_seconds;

#[test]
fn frame_time_is_capped_at_200_ms() {
    assert_eq!(frame_seconds(0), 0.0);
    assert_eq!(frame_seconds(16), 0.016f32);
    assert_eq!(frame_seconds(200), 0.2f32);
    // `elapsed < 201 ? elapsed : 200`, so 201 and above clamp to 200.
    assert_eq!(frame_seconds(201), 0.2f32);
    assert_eq!(frame_seconds(5000), 0.2f32);
}
