//! Covers the pedestrian's heading computation toward a point and the render-property pedestrian cap.
#![allow(clippy::all)]
use super::*;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

/// Behaviour: a point 3 east and 4 south gives the unit heading (0.6, 0, 0.8). Why: the original divides the planar offset by its length.
#[test]
fn heading_is_the_normalized_planar_offset() {
    let o = orientation_toward(&v(0.0, 0.0, 0.0), &v(3.0, 0.0, 4.0));
    assert!(close(o.x, 0.6) && close(o.z, 0.8), "{o:?}");
    assert_eq!(o.y, 0.0);
}

/// Behaviour: the height of the target does not tilt the heading. Why: the original takes the y offset as the position's y minus itself, which is zero.
#[test]
fn target_height_is_ignored() {
    let o = orientation_toward(&v(0.0, 0.0, 0.0), &v(3.0, 500.0, 4.0));
    assert!(close(o.x, 0.6) && close(o.z, 0.8), "{o:?}");
    assert_eq!(o.y, 0.0);
}

/// Behaviour: the position's own height does not matter either. Why: only differences of x and z enter the length.
#[test]
fn own_height_is_ignored() {
    let o = orientation_toward(&v(0.0, 77.0, 0.0), &v(3.0, 0.0, 4.0));
    assert!(close(o.x, 0.6) && close(o.z, 0.8), "{o:?}");
    assert_eq!(o.y, 0.0);
}

/// Behaviour: the same point gives the default heading (0, 0, 1). Why: a length within the orientation epsilon falls back to facing +z.
#[test]
fn same_point_faces_default_direction() {
    let o = orientation_toward(&v(5.0, 1.0, 7.0), &v(5.0, 1.0, 7.0));
    assert_eq!((o.x, o.y, o.z), (0.0, 0.0, 1.0));
}

/// Behaviour: a target a millionth of a unit away still gives the default heading. Why: it is below the orientation epsilon.
#[test]
fn tiny_offset_faces_default_direction() {
    let o = orientation_toward(&v(0.0, 0.0, 0.0), &v(1e-6, 0.0, 0.0));
    assert_eq!((o.x, o.y, o.z), (0.0, 0.0, 1.0));
}

/// Behaviour: a target a thousandth of a unit away is normalized. Why: it is above the epsilon, so the real direction is used.
#[test]
fn small_offset_above_epsilon_is_normalized() {
    let o = orientation_toward(&v(0.0, 0.0, 0.0), &v(1e-3, 0.0, 0.0));
    assert!(close(o.x, 1.0) && o.z == 0.0, "{o:?}");
}

/// Behaviour: a target to the north-west gives negative components. Why: the offset keeps its sign through the division.
#[test]
fn negative_offsets_keep_their_sign() {
    let o = orientation_toward(&v(10.0, 0.0, 10.0), &v(7.0, 0.0, 6.0));
    assert!(close(o.x, -0.6) && close(o.z, -0.8), "{o:?}");
}

/// Behaviour: the heading has length one for any usable offset. Why: the offset is scaled by one over its length.
#[test]
fn heading_has_unit_length() {
    let o = orientation_toward(&v(1.0, 0.0, 2.0), &v(40.0, 0.0, -17.0));
    let len = (o.x * o.x + o.y * o.y + o.z * o.z).sqrt();
    assert!(close(len, 1.0), "{len}");
}

/// Behaviour: an infinite own height makes every component NaN. Why: the original's y offset is the height minus itself, which is NaN for infinity, and a NaN length is not within the epsilon.
#[test]
fn infinite_own_height_gives_nan() {
    let o = orientation_toward(&v(0.0, f32::INFINITY, 0.0), &v(3.0, 0.0, 4.0));
    assert!(o.x.is_nan() && o.y.is_nan() && o.z.is_nan(), "{o:?}");
}

/// Behaviour: zero density gives zero pedestrians. Why: the cap is the count times the density.
#[test]
fn zero_density_gives_zero_cap() {
    assert_eq!(render_max_count(1000, 0.0), 0);
}

/// Behaviour: a density of one passes the count through. Why: count times one rounds to the count.
#[test]
fn unit_density_keeps_the_count() {
    assert_eq!(render_max_count(1000, 1.0), 1000);
}

/// Behaviour: half density halves an even count. Why: the product is an exact integer.
#[test]
fn half_density_halves_the_count() {
    assert_eq!(render_max_count(100, 0.5), 50);
}

/// Behaviour: a product of 1.5 becomes 2 and 2.5 becomes 2. Why: the original rounds by adding 1.5 * 2^23, which rounds ties to even.
#[test]
fn ties_round_to_even() {
    assert_eq!(render_max_count(3, 0.5), 2);
    assert_eq!(render_max_count(5, 0.5), 2);
}

/// Behaviour: a product of 0.7 becomes 1 and 0.3 becomes 0. Why: the product is rounded to the nearest integer, not truncated.
#[test]
fn products_round_to_nearest() {
    assert_eq!(render_max_count(7, 0.1), 1);
    assert_eq!(render_max_count(3, 0.1), 0);
}

/// Behaviour: a density above one raises the cap. Why: the product is not clamped here.
#[test]
fn density_above_one_raises_the_cap() {
    assert_eq!(render_max_count(4000, 1.5), 6000);
}
