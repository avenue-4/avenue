//! Builds the resolution lists: a 1x filter, a fill from `kScreenSizes`, passes at aspect tolerances 0.01 and 0.2, a trim to the smallest entry plus the three closest when five or more remain, and a final reversal.

use super::*;

fn one_x(w: i32, h: i32) -> CgMode {
    CgMode { width: w, height: h, pixel_width: w, pixel_height: h, depth: 32 }
}
fn sizes(v: &[MacResItem]) -> Vec<(i32, i32)> {
    v.iter().map(|r| (r.width, r.height)).collect()
}

/// This `MacBook` (bounds 2056x1329 points): the only 1x mode that fits is 1920x1200 (the larger
/// 1x modes exceed the bounds, the scaled ones have pixels != points), so the natives are it
/// plus the first three kScreenSizes, ascending: the four buttons of the video options.
#[test]
fn retina_laptop_gets_the_1x_mode_and_the_classic_sizes() {
    let mut modes = vec![one_x(1920, 1200), one_x(1920, 1200), one_x(2336, 1460), one_x(2560, 1600), one_x(3456, 2234)];
    modes.push(CgMode { width: 2056, height: 1329, pixel_width: 4112, pixel_height: 2658, depth: 32 });
    let l = init_display_info(&modes, (2056.0, 1329.0), false);
    assert_eq!(sizes(&l.natives), [(800, 600), (1024, 768), (1280, 1024), (1920, 1200)]);
    assert_eq!(sizes(&l.resolutions), [(1920, 1200), (800, 600), (1024, 768), (1280, 1024), (1600, 1200)]);
}

/// A 16:9 monitor: the three 16:9 modes pass the 0.01 test, none of the 4:3 / 5:4 ones the
/// 0.2 one, so 800x600 completes the four.
#[test]
fn wide_monitor_keeps_its_aspect_and_800x600() {
    let modes = [
        one_x(1920, 1080),
        one_x(1280, 720),
        one_x(1600, 900),
        one_x(1024, 768),
        CgMode { width: 1920, height: 1080, pixel_width: 3840, pixel_height: 2160, depth: 32 },
    ];
    let l = init_display_info(&modes, (1920.0, 1080.0), false);
    assert_eq!(sizes(&l.natives), [(800, 600), (1280, 720), (1600, 900), (1920, 1080)]);
}

/// Five modes of the display's aspect: the smallest stays, with the three largest.
#[test]
fn five_matching_modes_are_trimmed_to_four() {
    let modes = [one_x(2560, 1600), one_x(1920, 1200), one_x(1680, 1050), one_x(1440, 900), one_x(1280, 800)];
    let l = init_display_info(&modes, (2560.0, 1600.0), false);
    assert_eq!(sizes(&l.natives), [(1280, 800), (1680, 1050), (1920, 1200), (2560, 1600)]);
}

/// Modes under 800x600, 16-bit ones and the Iris Pro 1680x944 are never listed.
#[test]
fn small_16_bit_and_iris_pro_modes_are_skipped() {
    let modes = [one_x(640, 480), CgMode { depth: 16, ..one_x(1440, 900) }, one_x(1680, 944)];
    let l = init_display_info(&modes, (1680.0, 1050.0), true);
    assert_eq!(sizes(&l.resolutions), K_SCREEN_SIZES);
}
