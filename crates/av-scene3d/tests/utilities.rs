//! The 3D math helpers: the double-area normal, random unit directions, the "align" frames
//! (automata, particles and shadows orient along a direction with them) and the vector members the
//! audio code uses. Exact values are worked out by hand; frames are checked as rotations.

use av_scene3d::utilities::{
    Matrix3, SCENE_K_ONE, SCENE_K_ZERO, Vector3, Vector3Ops, align_dir_to_x_with_y_up, align_dir_to_z_with_y_up,
    align_x_to_dir_with_y_up, align_y_to_dir, align_z_to_dir_with_y_up, random_direction2, random_direction3,
    triangle_double_area_normal,
};
use framework::cast::*;
use framework::random::Random;

type V = av_iface::types::Vector3;

fn norm(v: Vector3) -> Vector3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

fn col(m: &Matrix3, c: usize) -> Vector3 {
    [m[c], m[3 + c], m[6 + c]]
}

fn dot(a: Vector3, b: Vector3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector3, b: Vector3) -> Vector3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn close(a: Vector3, b: Vector3) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5)
}

/// The columns are unit length, pairwise orthogonal and right-handed (col0 x col1 = col2).
fn assert_rotation(m: &Matrix3, what: &str) {
    let (c0, c1, c2) = (col(m, 0), col(m, 1), col(m, 2));
    for (i, c) in [c0, c1, c2].iter().enumerate() {
        assert!((dot(*c, *c) - 1.0).abs() < 1e-5, "{what}: column {i} is not unit: {m:?}");
    }
    assert!(dot(c0, c1).abs() < 1e-5 && dot(c0, c2).abs() < 1e-5 && dot(c1, c2).abs() < 1e-5, "{what}: {m:?}");
    assert!(close(cross(c0, c1), c2), "{what}: not right-handed: {m:?}");
}

fn transpose(m: &Matrix3) -> Matrix3 {
    [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]
}

fn bits(m: &Matrix3) -> [u32; 9] {
    m.map(f32::to_bits)
}

/// Unit directions that are neither straight up nor straight down.
fn directions() -> Vec<Vector3> {
    [[1.0, 2.0, 3.0], [-3.0, 0.5, 1.0], [0.6, -0.8, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.2, 0.9, -0.3]]
        .into_iter()
        .map(norm)
        .collect()
}

/// For any triangle the double-area normal equals the cross product of its edges, whatever the
/// triangle's position.
/// Why: the summed trapezoids are the cross product written so translations cancel exactly.
#[test]
fn the_double_area_normal_is_the_edge_cross_product() {
    let (p1, p2, p3) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0]);
    assert_eq!(triangle_double_area_normal(&p1, &p2, &p3), [0.0, -1.0, 1.0]);
    let shift = |p: [f32; 3]| [p[0] + 10.0, p[1] + 20.0, p[2] - 30.0];
    assert_eq!(triangle_double_area_normal(&shift(p1), &shift(p2), &shift(p3)), [0.0, -1.0, 1.0]);
    let (a, b, c) = ([1.0, 2.0, 3.0], [4.0, -1.0, 2.0], [0.5, 0.5, 5.0]);
    let e = cross([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    assert!(close(triangle_double_area_normal(&a, &b, &c), e));
}

/// Swapping two corners flips the normal; a triangle with two equal corners has none.
/// Why: the winding decides which side a face lights.
#[test]
fn the_double_area_normal_follows_the_winding() {
    let (a, b, c) = ([1.0, 2.0, 3.0], [4.0, -1.0, 2.0], [0.5, 0.5, 5.0]);
    let n = triangle_double_area_normal(&a, &b, &c);
    let m = triangle_double_area_normal(&a, &c, &b);
    assert!(close(n, m.map(|v| -v)));
    assert_eq!(triangle_double_area_normal(&a, &a, &b), [0.0, 0.0, 0.0]);
}

/// The 2D direction takes exactly two uniform draws in [-1, 1] and returns them scaled to unit
/// length; the first sample is always kept.
/// Why: particles depend on the generator's sequence; a different number of draws desyncs them.
#[test]
fn a_2d_direction_takes_two_draws_and_is_unit() {
    let mut rng = Random::new(12345);
    let mut twin = Random::new(12345);
    for _ in 0..50 {
        let d = random_direction2(&mut rng);
        let x = twin.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
        let y = twin.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
        assert!((d[0] * d[0] + d[1] * d[1] - 1.0).abs() < 1e-5, "{d:?}");
        let l = (x * x + y * y).sqrt();
        assert!((d[0] * l - x).abs() < 1e-5 && (d[1] * l - y).abs() < 1e-5, "along the drawn sample");
    }
    assert_eq!(rng.random_uint32_uniform_raw(), twin.random_uint32_uniform_raw());
    assert_eq!(rng.random_double_uniform(), twin.random_double_uniform(), "the generators are still in step");
}

/// The 3D direction draws triples until one lies inside the unit ball and not too close to its
/// centre, and returns that triple scaled to unit length.
/// Why: rejection sampling makes the directions uniform; the draw count must match the original.
#[test]
fn a_3d_direction_rejects_samples_outside_the_ball() {
    let mut rng = Random::new(777);
    let mut twin = Random::new(777);
    let mut retried = false;
    for _ in 0..40 {
        let d = random_direction3(&mut rng);
        let mut tries = 0;
        let s = loop {
            tries += 1;
            let s = [0; 3].map(|_| twin.random_double_range_uniform(-1.0, 1.0).to_f32_lossy());
            let l2 = s[0] * s[0] + s[1] * s[1] + s[2] * s[2];
            if l2 <= 1.0 && f64::from(l2) >= 0.0001 {
                break s;
            }
        };
        retried |= tries > 1;
        assert!((dot(d, d) - 1.0).abs() < 1e-5, "{d:?}");
        assert!(close(d, norm(s)), "the kept sample, normalised");
        assert_eq!(rng.random_double_uniform(), twin.random_double_uniform(), "same number of draws");
    }
    assert!(retried, "about half of the cube lies outside the ball: some sample was rejected");
}

/// Aligning z to straight up keeps the identity; signed zeros come from the `0 * k` terms.
/// Why: the sign of zero reaches the renderer's matrices and the differential tests.
#[test]
fn z_to_up_is_the_identity_with_signed_zeros() {
    let m = align_z_to_dir_with_y_up(&[0.0, 0.0, 1.0]);
    assert_eq!(m, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(m[3].is_sign_negative() && m[6].is_sign_negative() && m[7].is_sign_negative());
    assert!(m[1].is_sign_positive());
}

/// For any non-vertical direction, z points along it, x stays horizontal, and the frame is a
/// rotation.
/// Why: automata and particles are rotated into this frame.
#[test]
fn z_to_dir_frames_are_rotations_with_a_horizontal_x() {
    for d in directions() {
        let m = align_z_to_dir_with_y_up(&d);
        assert_eq!(col(&m, 2), d);
        assert_eq!(m[3], 0.0, "x axis is horizontal");
        assert_rotation(&m, "z to dir");
    }
}

/// A vertical direction has no horizontal part: the frame falls back to x = +z, y = +x and the
/// given direction as z, for up and down alike.
/// Why: the fallback avoids a division by zero.
#[test]
fn z_to_dir_falls_back_for_a_vertical_direction() {
    assert_eq!(align_z_to_dir_with_y_up(&[0.0, 1.0, 0.0]), [0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    assert_eq!(align_z_to_dir_with_y_up(&[0.0, -1.0, 0.0]), [0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 1.0, 0.0, 0.0]);
}

/// Aligning x to +x keeps the identity (with -0 in two places); for other directions x points
/// along it, z stays horizontal and the frame is a rotation.
/// Why: the shadow and automata frames use the x variant.
#[test]
fn x_to_dir_frames_are_rotations_with_a_horizontal_z() {
    let m = align_x_to_dir_with_y_up(&[1.0, 0.0, 0.0]);
    assert_eq!(m, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert!(m[2].is_sign_negative() && m[7].is_sign_negative());
    for d in directions() {
        let m = align_x_to_dir_with_y_up(&d);
        assert_eq!(col(&m, 0), d);
        assert_eq!(m[5], 0.0, "z axis is horizontal");
        assert_rotation(&m, "x to dir");
    }
    assert_eq!(align_x_to_dir_with_y_up(&[0.0, 1.0, 0.0]), [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
}

/// Aligning y: y points along the direction and the other two axes come from whichever of |x| and
/// |z| is larger; every result is a rotation. Straight up gives the identity.
/// Why: particles emitted along a direction use this frame.
#[test]
fn y_to_dir_frames_are_rotations() {
    assert_eq!(align_y_to_dir(&[0.0, 1.0, 0.0]), [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(align_y_to_dir(&[1.0, 0.0, 0.0]), [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    let mut more = directions();
    more.extend([[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], norm([0.1, 0.5, 2.0]), norm([-2.0, 0.5, 0.1])]);
    for d in more {
        let m = align_y_to_dir(&d);
        assert_eq!(col(&m, 1), d);
        assert_rotation(&m, "y to dir");
    }
}

/// The "direction to axis" frames are the transposes of the "axis to direction" frames, bit for
/// bit, signed zeros included.
/// Why: one maps the axis onto the direction, the other brings the direction back.
#[test]
fn dir_to_axis_frames_are_exact_transposes() {
    let mut all = directions();
    all.extend([[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]]);
    for d in all {
        let z = align_z_to_dir_with_y_up(&d);
        assert_eq!(bits(&align_dir_to_z_with_y_up(&d)), bits(&transpose(&z)), "z, {d:?}");
        let x = align_x_to_dir_with_y_up(&d);
        assert_eq!(bits(&align_dir_to_x_with_y_up(&d)), bits(&transpose(&x)), "x, {d:?}");
    }
}

/// The constants are +0 and 1.
/// Why: `zero()` builds from the constant; a -0 would change signs downstream.
#[test]
fn the_constants_are_plus_zero_and_one() {
    assert_eq!(SCENE_K_ZERO.to_bits(), 0);
    assert_eq!(SCENE_K_ONE, 1.0);
}

/// `zero`, `copy_of` and `assign` copy the three components; `assign` returns the receiver.
/// Why: the audio code copies listener and emitter positions this way.
#[test]
fn vector_construction_and_copies() {
    let z = <V as Vector3Ops>::zero();
    assert_eq!((z.x.to_bits(), z.y.to_bits(), z.z.to_bits()), (0, 0, 0));
    let a = V { x: 1.0, y: -2.0, z: 3.5 };
    assert_eq!(<V as Vector3Ops>::copy_of(&a), a);
    let mut b = V::default();
    let r: *const V = b.assign(&a);
    assert_eq!(b, a);
    assert!(std::ptr::eq(r, &raw const b));
}

/// Indexing reads and writes x, y and z by 0, 1 and 2.
/// Why: the audio code indexes the components in loops.
#[test]
fn vector_indexing_reads_and_writes_the_components() {
    let mut v = V { x: 1.0, y: 2.0, z: 3.0 };
    assert_eq!((v.at(0), v.at(1), v.at(2)), (1.0, 2.0, 3.0));
    *v.at_mut(1) = -5.0;
    *v.at_mut(2) += 1.0;
    assert_eq!(v, V { x: 1.0, y: -5.0, z: 4.0 });
}

/// An index outside 0..=2 panics instead of reading past the vector.
/// Why: memory safety; the original read whatever followed.
#[test]
#[should_panic(expected = "outside the vector")]
fn vector_index_3_panics() {
    V::default().at(3);
}

/// A negative index panics as well.
/// Why: the index is a signed int, as the original's.
#[test]
#[should_panic(expected = "outside the vector")]
fn vector_negative_index_panics() {
    let mut v = V::default();
    *v.at_mut(-1) = 0.0;
}

/// The length of (3, 4, 0) is 5; normalising it gives (0.6, 0.8, 0).
/// Why: emitter directions are normalised before panning.
#[test]
fn vector_length_and_normalize() {
    let mut v = V { x: 3.0, y: 4.0, z: 0.0 };
    assert_eq!(v.get_length(), 5.0);
    v.normalize();
    assert_eq!(v, V { x: 0.6, y: 0.8, z: 0.0 });
    let mut w = V { x: -2.0, y: 0.0, z: 0.0 };
    assert_eq!(*w.normalize(), V { x: -1.0, y: 0.0, z: 0.0 });
}

/// Normalising the zero vector has no guard: 1/0 is infinite and every component becomes NaN.
/// Why: callers must not normalise a zero vector; this documents what happens if they do.
#[test]
fn normalizing_the_zero_vector_gives_nan() {
    let mut v = <V as Vector3Ops>::zero();
    v.normalize();
    assert!(v.x.is_nan() && v.y.is_nan() && v.z.is_nan());
}
