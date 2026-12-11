//! Unit tests of the construction occupant's pure pieces: the random seeds, the leftover-rectangle search used when the lot is split for cranes and props, and the inverse transform used for bounds.

use super::*;

fn b(x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32) -> BoundingBox {
    bbox(x0, y0, z0, x1, y1, z1)
}

fn corners(r: &BoundingBox) -> [f32; 6] {
    [r.min.x, r.min.y, r.min.z, r.max.x, r.max.y, r.max.z]
}

fn at(sec: u32, min: u32, hour: u32, mday: u32, mon: u32, year: u32) -> LocalTime {
    LocalTime { sec, min, hour, mday, mon, year }
}

/// Behaviour: an invalid local date seeds the generator with the bare constant. Why: the original keeps only the constant when the julian day of the date is 0.
#[test]
fn seed_for_an_invalid_date_is_the_bare_constant() {
    assert_eq!(s_random_seed(at(1, 2, 3, 40, 0, 100)), 0xec09_c32a);
}

/// Behaviour: the program-start seed is the seconds since Julian day 0 xored with the constant. Why: the original builds
/// this `sRandom` in its file's static initializer, before the time module sets its reference date, so nothing is
/// subtracted; it multiplies the Julian day by 86400, adds the time of day in seconds and xors with 0xec09c32a.
#[test]
fn static_seed_counts_seconds_since_julian_day_zero() {
    let jday = JulianDate::new(1, 1, 1901).jday();
    assert_ne!(jday, 0);
    let seed = s_random_seed(at(5, 2, 1, 1, 0, 1));
    let expect = jday.wrapping_mul(86_400).wrapping_add(3600 + 120 + 5) ^ 0xec09_c32a;
    assert_eq!(seed, expect);
    assert_eq!(seed, static_random_seed(at(5, 2, 1, 1, 0, 1), RANDOM_SEED_XOR));
}

/// Behaviour: one more day moves the seed's base by exactly one day of seconds. Why: the day count is multiplied by 86400 before the xor.
#[test]
fn seed_advances_a_day_of_seconds_per_day() {
    let day_one = s_random_seed(at(0, 0, 0, 10, 5, 105)) ^ 0xec09_c32a;
    let day_two = s_random_seed(at(0, 0, 0, 11, 5, 105)) ^ 0xec09_c32a;
    assert_eq!(day_two.wrapping_sub(day_one), 86_400);
}

/// Behaviour: the time of day adds 3600 per hour, 60 per minute and 1 per second. Why: that is the original's sum, taken before the xor.
#[test]
fn seed_adds_the_time_of_day() {
    let midnight = s_random_seed(at(0, 0, 0, 10, 5, 105)) ^ 0xec09_c32a;
    let later = s_random_seed(at(7, 3, 2, 10, 5, 105)) ^ 0xec09_c32a;
    assert_eq!(later.wrapping_sub(midnight), 2 * 3600 + 3 * 60 + 7);
}

/// Behaviour: the static-init seed has no xor and is 0 for an invalid date. Why: the second seed helper computes the same sum but without the constant.
#[test]
fn static_init_seed_has_no_xor() {
    assert_eq!(static_init_seed(at(1, 2, 3, 40, 0, 100)), 0);
    let day_one = static_init_seed(at(0, 0, 0, 10, 5, 105));
    let day_two = static_init_seed(at(0, 0, 0, 11, 5, 105));
    assert_eq!(day_two.wrapping_sub(day_one), 86_400);
    assert_eq!(static_init_seed(at(7, 3, 2, 10, 5, 105)).wrapping_sub(day_one), 2 * 3600 + 3 * 60 + 7);
}

/// Behaviour: when the removed rectangle sits in the middle, all four leftovers have the same area and the first one (below it in z) is kept. Why: the original keeps the first piece with the largest positive area, comparing with a strict greater-than.
#[test]
fn remove_rectangle_keeps_the_first_of_equal_pieces() {
    let mut a = b(0.0, 0.0, 0.0, 10.0, 1.0, 10.0);
    ConstructionOccupant::remove_rectangle(&mut a, &b(4.0, 0.0, 4.0, 6.0, 1.0, 6.0));
    assert_eq!(corners(&a), [0.0, 0.0, 0.0, 10.0, 1.0, 4.0]);
}

/// Behaviour: the largest leftover wins. Why: the original compares the areas of the four pieces and keeps the biggest.
#[test]
fn remove_rectangle_keeps_the_largest_leftover() {
    let mut a = b(0.0, 0.0, 0.0, 10.0, 1.0, 10.0);
    ConstructionOccupant::remove_rectangle(&mut a, &b(0.0, 0.0, 0.0, 8.0, 1.0, 2.0));
    assert_eq!(corners(&a), [0.0, 0.0, 2.0, 10.0, 1.0, 10.0]);
}

/// Behaviour: when the removed rectangle sticks out on the high-x side only, the leftover is the strip on the low-x side. Why: that piece, cut at the removed rectangle's minimum x, is the only one with positive area.
#[test]
fn remove_rectangle_can_leave_the_low_x_strip() {
    let mut a = b(0.0, 0.0, 0.0, 10.0, 1.0, 10.0);
    ConstructionOccupant::remove_rectangle(&mut a, &b(6.0, 0.0, -5.0, 20.0, 1.0, 15.0));
    assert_eq!(corners(&a), [0.0, 0.0, 0.0, 6.0, 1.0, 10.0]);
}

/// Behaviour: when the removed rectangle covers everything, nothing is left and the maximum corner collapses onto the minimum. Why: no piece has a positive area, so the original sets the maximum equal to the minimum.
#[test]
fn remove_rectangle_covering_everything_collapses_the_box() {
    let mut a = b(0.0, 0.0, 0.0, 10.0, 1.0, 10.0);
    ConstructionOccupant::remove_rectangle(&mut a, &b(-1.0, 0.0, -1.0, 11.0, 1.0, 11.0));
    assert_eq!(corners(&a), [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

/// Behaviour: the removal never changes the height of the box. Why: the pieces are cut in x and z only.
#[test]
fn remove_rectangle_keeps_the_height() {
    let mut a = b(0.0, 2.0, 0.0, 10.0, 7.0, 10.0);
    ConstructionOccupant::remove_rectangle(&mut a, &b(0.0, 0.0, 0.0, 8.0, 1.0, 2.0));
    assert_eq!((a.min.y, a.max.y), (2.0, 7.0));
}

/// Behaviour: an inverse transform with no flags is the negated translation with the scale untouched. Why: with neither rotation nor scale flagged, the original only negates x, y and z.
#[test]
fn inverse_without_flags_negates_the_translation() {
    let t = Transform { generation: 7, flags: 0, rot: Matrix3::default(), trans_scale: [1.0, 2.0, 3.0, 5.0] };
    let inv = bounds_inverse_transform(&t);
    assert_eq!(inv.trans_scale, [-1.0, -2.0, -3.0, 5.0]);
    assert_eq!(inv.flags, 0);
    assert_eq!(inv.generation, 1);
}

/// Behaviour: with the scale flag the inverse stores 1/s and scales the negated translation by it. Why: the original replaces the scale with its reciprocal and multiplies the translation by that.
#[test]
fn inverse_with_scale_uses_the_reciprocal() {
    let t = Transform { generation: 0, flags: 2, rot: Matrix3::default(), trans_scale: [2.0, 4.0, 6.0, 2.0] };
    let inv = bounds_inverse_transform(&t);
    assert_eq!(inv.trans_scale, [-1.0, -2.0, -3.0, 0.5]);
    assert_eq!(inv.flags, 2);
}

/// Behaviour: with the rotation flag the inverse transposes the rotation and rotates the negated translation by it. Why: the inverse of a pure rotation is its transpose, and the original applies the transposed matrix to the negated translation.
#[test]
fn inverse_with_rotation_transposes_and_turns_the_translation() {
    let v = |x, y, z| Vector3 { x, y, z };
    let rot = Matrix3 { rows: [v(0.0, -1.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0)] };
    let t = Transform { generation: 0, flags: 4, rot, trans_scale: [1.0, 2.0, 3.0, 1.0] };
    let inv = bounds_inverse_transform(&t);
    assert_eq!(inv.rot.rows, [v(0.0, 1.0, 0.0), v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0)]);
    assert_eq!(inv.trans_scale, [-2.0, 1.0, -3.0, 1.0]);
}

/// Behaviour: without the rotation flag the matrix is copied unchanged. Why: the original transposes only when the rotation flag is set.
#[test]
fn inverse_without_rotation_flag_keeps_the_matrix() {
    let v = |x, y, z| Vector3 { x, y, z };
    let rot = Matrix3 { rows: [v(0.0, -1.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0)] };
    let t = Transform { generation: 0, flags: 2, rot, trans_scale: [0.0, 0.0, 0.0, 1.0] };
    assert_eq!(bounds_inverse_transform(&t).rot, rot);
}

/// The cells of the construction-site textures of the cell rect `(x1, z1)..=(x2, z2)` in a city of `n` x `n` cells
/// with no water.
fn site_cells(x1: i32, z1: i32, x2: i32, z2: i32, n: u32) -> Vec<(u16, u16)> {
    seed_s_random(1);
    let r = av_iface::GridRect { x1, y1: z1, x2, y2: z2 };
    ConstructionOccupant::lot_texture_specs(&r, n, n, |_, _| false).iter().map(|s| s.cell()).collect()
}

/// Behaviour: a construction site at cells (300..=301, 400..=401) of a 512 cell city, and at (1000..=1001,
/// 1020..=1021) of a 1024 cell city, lays its dirt textures on exactly those cells. Why: the site textures stored
/// only the low byte of each cell, so a giant city's site drew 256 cells away from the lot being built.
#[test]
fn site_textures_keep_giant_cells() {
    assert_eq!(site_cells(300, 400, 301, 401, 512), [(300, 400), (300, 401), (301, 400), (301, 401)]);
    assert_eq!(site_cells(1000, 1020, 1001, 1021, 1024), [(1000, 1020), (1000, 1021), (1001, 1020), (1001, 1021)]);
}

/// Behaviour: a site in a 256 cell city keeps the original's byte cells, with zero high bytes. Why: standard cities
/// stay bit-identical to the original.
#[test]
fn site_textures_of_a_standard_city_are_unchanged() {
    seed_s_random(1);
    let r = av_iface::GridRect { x1: 254, y1: 254, x2: 256, y2: 256 };
    let specs = ConstructionOccupant::lot_texture_specs(&r, 256, 256, |_, _| false);
    let cells: Vec<(u8, u8)> = specs.iter().map(|s| (s.flag_44, s.flag_45)).collect();
    assert_eq!(cells, [(254, 254), (254, 255), (255, 254), (255, 255)]);
    assert!(specs.iter().all(|s| s.cell_hi == [0, 0]));
}
