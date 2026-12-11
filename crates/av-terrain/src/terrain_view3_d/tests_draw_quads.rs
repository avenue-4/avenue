//! Tests `DrawTerrainQuad` and `DrawTexturedTerrainQuad` against reference output produced with the same script and format.
//! Also covers the alpha bit trick, `f2i(x1 + 49152.0f) - 1195376640` and `v12 - (v12 >> 8)`.
use super::*;

#[test]
fn r_o1_07b_textured_quad_alpha() {
    // 49152.0f = 0x47400000; x1 = 1.0 soma 256 ulps (2^-8) -> 256 - 1 = 255.
    assert_eq!(textured_quad_alpha(0.0), 0);
    assert_eq!(textured_quad_alpha(1.0), 255);
    assert_eq!(textured_quad_alpha(0.5), 128);
    // 0.25 * 256 = 64; 0.999 * 256 = 255.744 rounds to 256 -> 255.
    assert_eq!(textured_quad_alpha(0.25), 64);
    assert_eq!(textured_quad_alpha(0.999), 255);
    // 0.998 * 256 = 255.488 -> 255 -> 255 - 0.
    assert_eq!(textured_quad_alpha(0.998), 255);
}
