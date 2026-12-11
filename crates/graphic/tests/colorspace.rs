//! Colour-space helpers (`graphic::simgl::colorspace`): expected values come
//! from the textbook formulas on hand-picked colours, not from recorded data.

use graphic::simgl::colorspace::*;

const PRIMARIES: [(u8, u8, u8); 6] =
    [(255, 0, 0), (255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255)];

fn near(a: u8, b: u8, tol: u8) -> bool {
    a.abs_diff(b) <= tol
}

#[test]
fn hsb_u8_primaries_have_hue_at_multiples_of_sixty_degrees() {
    // Hue is stored as degrees * 255 / 360: 0, 42.5, 85, 127.5, 170, 212.5.
    let hues = [0u8, 42, 85, 127, 170, 212];
    for ((r, g, b), want_h) in PRIMARIES.into_iter().zip(hues) {
        let (h, s, v) = rgb_to_hsb_u8(r, g, b);
        assert!(near(h, want_h, 1), "hue of {:?}: {h} vs {want_h}", (r, g, b));
        assert_eq!((s, v), (255, 255));
    }
}

#[test]
fn hsb_u8_greys_have_no_hue_or_saturation_and_black_is_all_zero() {
    for v in [1u8, 64, 128, 255] {
        assert_eq!(rgb_to_hsb_u8(v, v, v), (0, 0, v));
        assert_eq!(hsb_to_rgb_u8(77, 0, v), (v, v, v));
    }
    assert_eq!(rgb_to_hsb_u8(0, 0, 0), (0, 0, 0));
}

#[test]
fn hsb_u8_saturation_is_range_over_max() {
    // max = 200, min = 100 -> s = 100 / 200 of the byte range.
    let (_, s, v) = rgb_to_hsb_u8(200, 100, 100);
    assert_eq!(v, 200);
    assert!(near(s, 127, 1));
}

#[test]
fn hsb_float_primaries_use_degrees() {
    let degrees = [0.0f32, 60.0, 120.0, 180.0, 240.0, 300.0];
    for ((r, g, b), want) in PRIMARIES.into_iter().zip(degrees) {
        assert_eq!(hsb_to_rgb_f(want, 1.0, 1.0), (r, g, b), "hue {want}");
    }
}

#[test]
fn hsb_float_value_scales_brightness_and_zero_saturation_is_grey() {
    assert_eq!(hsb_to_rgb_f(0.0, 0.0, 0.5), (127, 127, 127));
    assert_eq!(hsb_to_rgb_f(0.0, 1.0, 0.0), (0, 0, 0));
    assert_eq!(hsb_to_rgb_f(120.0, 1.0, 0.5), (0, 127, 0));
}

#[test]
fn hsb_float_forward_keeps_value_as_the_max_channel() {
    let (_, _, v) = rgb_to_hsb_f(0, 51, 0, 0.0);
    assert_eq!(v, 51.0);
    let (_, _, v) = rgb_to_hsb_f(255, 0, 0, 0.0);
    assert_eq!(v, 255.0);
}

#[test]
fn hsb_u8_round_trips_primaries() {
    for (r, g, b) in PRIMARIES {
        let (h, s, v) = rgb_to_hsb_u8(r, g, b);
        let (r2, g2, b2) = hsb_to_rgb_u8(h, s, v);
        assert!(near(r, r2, 8) && near(g, g2, 8) && near(b, b2, 8), "{:?} -> {:?}", (r, g, b), (r2, g2, b2));
    }
}

#[test]
fn hls_u8_grey_has_lightness_only_and_primaries_have_half_lightness() {
    assert_eq!(rgb_to_hls_u8(90, 90, 90), (0, 90, 0));
    assert_eq!(hls_to_rgb_u8(10, 90, 0), (90, 90, 90));
    // Lightness is (max + min) / 2: 127 for a pure primary.
    for (r, g, b) in PRIMARIES {
        let (_, l, _) = rgb_to_hls_u8(r, g, b);
        assert_eq!(l, 127, "{:?}", (r, g, b));
    }
}

#[test]
fn hls_float_forward_reports_half_lightness_for_primaries() {
    for (r, g, b) in PRIMARIES {
        let (_, l, s) = rgb_to_hls_f(r, g, b, 0.0);
        assert!((l - 0.5).abs() < 0.01, "lightness {l}");
        assert!(s > 0.0, "saturation {s}");
    }
}

#[test]
fn hls_float_inverse_maps_degrees_to_primaries() {
    let degrees = [0.0f32, 60.0, 120.0, 180.0, 240.0, 300.0];
    for ((r, g, b), deg) in PRIMARIES.into_iter().zip(degrees) {
        let (r2, g2, b2) = hls_to_rgb_f(deg, 0.5, 1.0);
        assert!(near(r, r2, 2) && near(g, g2, 2) && near(b, b2, 2), "{deg}: {:?}", (r2, g2, b2));
    }
}

#[test]
fn hls_float_zero_saturation_is_grey_at_the_lightness() {
    let (r, g, b) = hls_to_rgb_f(200.0, 0.4, 0.0);
    assert_eq!(r, g);
    assert_eq!(g, b);
    assert!(near(r, 102, 1), "{r}");
}

#[test]
fn cym_is_the_one_complement_and_is_an_involution() {
    assert_eq!(rgb_to_cym(0, 255, 100), (255, 0, 155));
    for (a, b, c) in [(0u8, 0, 0), (1, 2, 3), (255, 128, 7)] {
        let (x, y, z) = rgb_to_cym(a, b, c);
        assert_eq!(cym_to_rgb(x, y, z), (a, b, c));
    }
}

#[test]
fn cymk_black_key_is_the_smallest_rgb_channel() {
    // K = min(r, g, b); each of C, Y, M is the channel complement minus K.
    assert_eq!(rgb_to_cymk(10, 20, 30), (245 - 10, 235 - 10, 225 - 10, 10));
    assert_eq!(rgb_to_cymk(0, 0, 0), (255, 255, 255, 0));
}

#[test]
fn cymk_to_rgb_complements_the_sum_of_ink_and_key() {
    assert_eq!(cymk_to_rgb(0, 0, 0, 0), (255, 255, 255));
    assert_eq!(cymk_to_rgb(100, 50, 0, 20), (135, 185, 235));
    assert_eq!(cymk_to_rgb(255, 255, 255, 0), (0, 0, 0));
}
