use super::view3d_win::*;

/// Row arithmetic for the mayor rating bar: the value is offset by 100, clamped when negative, compared against 201, then divided by 200 using a multiply-by-reciprocal.
#[test]
fn mayor_rating_row_follows_the_disassembly() {
    assert_eq!(mayor_rating_row(0, 64), 32); // 100 * 64 / 200
    assert_eq!(mayor_rating_row(-100, 64), 0);
    assert_eq!(mayor_rating_row(-128, 64), 0); // -28 -> cmovs 0
    assert_eq!(mayor_rating_row(127, 64), 63); // 200 * 64 / 200 = 64 >= 64 -> 63
    assert_eq!(mayor_rating_row(100, 64), 63);
    assert_eq!(mayor_rating_row(99, 64), 63); // 199 * 64 / 200 = 63
    assert_eq!(mayor_rating_row(1, 3), 1); // 101 * 3 / 200 = 1 (unsigned floor)
    assert_eq!(mayor_rating_row(0, 0), -1); // 0 >= 0 -> height - 1
}

/// The post-city-init row value is computed by multiplying and then dividing by 200 with signed division. There is no clamp, so a rating below -100 gives a negative row, rounded toward zero.
#[test]
fn initial_row_is_signed_and_unclamped() {
    assert_eq!(mayor_rating_initial_row(0, 64), 32);
    assert_eq!(mayor_rating_initial_row(127, 64), 72);
    assert_eq!(mayor_rating_initial_row(-128, 64), -8); // -28 * 64 = -1792 / 200 = -8.96 -> -8
    assert_eq!(mayor_rating_initial_row(-101, 199), 0); // -199 / 200 -> 0
}

#[test]
fn arrow_delta_is_clamped_to_three() {
    assert_eq!(mayor_arrow_delta(10, 3), 3);
    assert_eq!(mayor_arrow_delta(3, 10), -3);
    assert_eq!(mayor_arrow_delta(5, 4), 1);
    assert_eq!(mayor_arrow_delta(4, 4), 0);
    assert_eq!(mayor_arrow_delta(i32::MIN, 1), 3); // The 32-bit subtraction wraps on overflow rather than saturating.
}

/// The RCI zone colours are packed as ARGB values: R `0xff00c800`, C `0xff0000c8`, I `0xffc8c800`.
#[test]
fn rci_colors_from_the_static_records() {
    let got: Vec<u32> = RCI_METERS.iter().map(|r| rci_color(&r.color)).collect();
    assert_eq!(got, vec![0xff00_c800, 0xff00_00c8, 0xffc8_c800]);
}
