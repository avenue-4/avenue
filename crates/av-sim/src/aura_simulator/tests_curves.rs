//! The aura simulator's cell arithmetic and the grid-to-grid helpers.

use super::tests_support::*;
use super::*;
use av_testkit::World;

/// Behaviour: funding scales only a positive park effect, truncated toward zero. Why: the original multiplies the source value by the department funding only when it is above zero, then converts to a short.
#[test]
fn funding_scales_only_positive_values() {
    let mut d = 100i16;
    assign_with_factor(&mut d, 3, &0.5);
    assert_eq!(d, 1);
    assign_with_factor(&mut d, -7, &0.5);
    assert_eq!(d, -7);
    assign_with_factor(&mut d, 0, &0.5);
    assert_eq!(d, 0);
}

/// Behaviour: a zero budget removes positive effects but keeps negative ones. Why: negative values are never multiplied by the funding factor.
#[test]
fn zero_funding_keeps_negative_effects() {
    let mut d = 0i16;
    assign_with_factor(&mut d, 90, &0.0);
    assert_eq!(d, 0);
    assign_with_factor(&mut d, -90, &0.0);
    assert_eq!(d, -90);
}

/// Behaviour: further budget grids add onto the first one. Why: the original adds the (scaled) value to the cell and truncates the float sum toward zero.
#[test]
fn add_with_factor_truncates_the_sum() {
    let mut d = 10i16;
    add_with_factor(&mut d, 5, &0.5);
    assert_eq!(d, 12);
    let mut d = -10i16;
    add_with_factor(&mut d, 3, &0.5);
    assert_eq!(d, -8);
    let mut d = 10i16;
    add_with_factor(&mut d, -4, &0.5);
    assert_eq!(d, 6);
}

/// Behaviour: a cell marked "no aura" (-128) stays so whatever is added. Why: every curve adder of the original returns at once for -128.
#[test]
fn no_aura_cells_are_never_changed() {
    let c = curve(&[(0.0, 50.0)]);
    let mut d = -128i8;
    add_curve_i16(&mut d, 100, Some(&c));
    add_curve_u8(&mut d, 100, None);
    add_curve_i8(&mut d, 100, None);
    add_curve_f32(&mut d, 100.0, Some(&c));
    add_trip_length_curve(&mut d, 3, Some(&c));
    assert_eq!(d, -128);
}

/// Behaviour: sums saturate at -127 and 127. Why: the original never lets a sum turn into the -128 mark and caps the top of the byte.
#[test]
fn curve_sums_clamp_to_the_byte_range() {
    let mut d = 100i8;
    add_curve_i16(&mut d, 100, None);
    assert_eq!(d, 127);
    let mut d = -100i8;
    add_curve_i16(&mut d, -100, None);
    assert_eq!(d, -127);
    let mut d = -100i8;
    add_curve_i16(&mut d, -28, None);
    assert_eq!(d, -127, "exactly -128 becomes -127");
    let mut d = 120i8;
    add_curve_i16(&mut d, 7, None);
    assert_eq!(d, 127);
}

/// Behaviour: with a curve the source value is mapped before it is added. Why: the original adds the curve output of the source value to the cell and truncates.
#[test]
fn curve_maps_the_source_value() {
    let c = curve(&[(0.0, 0.0), (100.0, 50.0)]);
    let mut d = 10i8;
    add_curve_u8(&mut d, 40, Some(&c));
    assert_eq!(d, 30);
    let mut d = 10i8;
    add_curve_f32(&mut d, 40.0, Some(&c));
    assert_eq!(d, 30);
}

/// Behaviour: crime counts are unsigned, aura grid sources are signed. Why: the byte adders of the original differ only in how the source byte is widened.
#[test]
fn byte_sources_widen_by_their_sign() {
    let mut d = -100i8;
    add_curve_u8(&mut d, 200, None);
    assert_eq!(d, 100);
    let mut d = 0i8;
    add_curve_i8(&mut d, -5, None);
    assert_eq!(d, -5);
}

/// Behaviour: a tract with no recorded trip counts as the longest trip; without a trip curve nothing changes. Why: the original replaces a zero length with 255 and returns early without a curve.
#[test]
fn zero_trip_length_is_treated_as_255() {
    let c = curve(&[(0.0, 0.0), (255.0, -100.0)]);
    let mut d = 50i8;
    add_trip_length_curve(&mut d, 0, Some(&c));
    assert_eq!(d, -50);
    let mut d = 50i8;
    add_trip_length_curve(&mut d, 0, None);
    assert_eq!(d, 50);
}

/// Behaviour: grids of the same resolution pair tract by tract. Why: with equal shifts the original passes the source value at the same position.
#[test]
fn equal_resolution_pairs_the_same_tract() {
    let dst = grid::<i16>(4, 8, 0);
    let src = grid::<i16>(4, 8, 0);
    put(&src, 1, 0, 9);
    put(&src, 0, 1, -4);
    process_two_grids_with_callback_i16(&*dst, &*src, &mut |d, v| *d = v);
    assert_eq!((get(&dst, 1, 0), get(&dst, 0, 1), get(&dst, 0, 0)), (9, -4, 0));
}

/// Behaviour: a coarse source spreads over all the fine tracts it covers. Why: the original visits each source tract and hands its value to the square of destination tracts.
#[test]
fn coarse_source_covers_the_fine_destination() {
    let dst = grid::<i16>(2, 8, 0);
    let src = grid::<i16>(4, 8, 0);
    put(&src, 1, 0, 7);
    process_two_grids_with_callback_i16(&*dst, &*src, &mut |d, v| *d = v);
    for (x, z) in [(2, 0), (3, 0), (2, 1), (3, 1)] {
        assert_eq!(get(&dst, x, z), 7);
    }
    assert_eq!(get(&dst, 1, 0), 0);
}

/// Behaviour: a fine source is averaged into each coarse tract, rounding down. Why: the original sums the covered tracts and shifts right twice (arithmetic), so negative sums round down too.
#[test]
fn fine_source_is_averaged_rounding_down() {
    let dst = grid::<i16>(4, 8, 0);
    let src = grid::<i16>(2, 8, 0);
    for (x, z, v) in [(0, 0, 1), (1, 0, 2), (0, 1, 3), (1, 1, 5), (2, 0, -1)] {
        put(&src, x, z, v);
    }
    process_two_grids_with_callback_i16(&*dst, &*src, &mut |d, v| *d = v);
    assert_eq!(get(&dst, 0, 0), 2);
    assert_eq!(get(&dst, 1, 0), -1);
}

/// Behaviour: school and health bonuses reach only tracts with a residential lot. Why: the original looks up the lot at each destination tract and applies the callback for zone types 1 to 3 only.
#[test]
fn residential_only_helper_skips_other_lots() {
    let lots = Lots::new(vec![
        Lot { zone: 1, rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }, ..Lot::default() },
        Lot { zone: 3, rect: GridRect { x1: 1, y1: 0, x2: 1, y2: 0 }, ..Lot::default() },
        Lot { zone: 4, rect: GridRect { x1: 0, y1: 1, x2: 0, y2: 1 }, ..Lot::default() },
        Lot { zone: 0, rect: GridRect { x1: 1, y1: 1, x2: 1, y2: 1 }, ..Lot::default() },
    ]);
    let _w = World::builder().lot_manager(lots).build();
    let dst = grid::<i8>(1, 4, 0);
    let src = grid::<u8>(1, 4, 5);
    process_two_grids_for_r_only_u8(&*dst, &*src, &mut |d, v| add_curve_u8(d, v, None));
    assert_eq!((get(&dst, 0, 0), get(&dst, 1, 0)), (5, 5));
    assert_eq!((get(&dst, 0, 1), get(&dst, 1, 1), get(&dst, 2, 2)), (0, 0, 0));
}

/// Behaviour: a coarse grade map covers every residential cell under each of its tracts. Why: with a non-zero source shift the original loops over source tracts and expands each over the cells.
#[test]
fn residential_only_helper_expands_a_coarse_source() {
    let lots = Lots::new(vec![Lot { zone: 2, rect: GridRect { x1: 2, y1: 0, x2: 3, y2: 1 }, ..Lot::default() }]);
    let _w = World::builder().lot_manager(lots).build();
    let dst = grid::<i8>(1, 4, 0);
    let src = grid::<f32>(2, 4, 0.0);
    put(&src, 1, 0, 6.0);
    process_two_grids_for_r_only_f32(&*dst, &*src, &mut |d, v| add_curve_f32(d, v, None));
    for (x, z) in [(2, 0), (3, 0), (2, 1), (3, 1)] {
        assert_eq!(get(&dst, x, z), 6);
    }
    assert_eq!(get(&dst, 1, 0), 0);
}
