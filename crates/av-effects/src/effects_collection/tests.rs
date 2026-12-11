use super::*;

/// The five distances and the two floats at byte offset 32 of the camera parameters.
#[test]
fn camera_params_ctor_constants() {
    let p = CameraParams::new();
    let bits: Vec<u32> = p.zoom_heights.iter().map(|f| f.to_bits()).collect();
    assert_eq!(bits, [0x451c4000, 0x449c4000, 0x441c4000, 0x439c0000, 0x431c0000]);
    assert_eq!(p.raw_words, [0, 0, 0x4080_0000, 0x40e0_0000]);
}
