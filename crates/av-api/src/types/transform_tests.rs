//! Covers assignment, in-place multiplication, rotation and point transformation for the transform type. Every value is exact in f32, so the checks need no tolerance except after rotation (sin/cos).
use super::*;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn identity() -> Matrix3 {
    Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] }
}

/// A quarter turn about +Z (row-major, rows dotted with the point) plus translation and scale.
fn sample(flags: u8) -> Transform {
    Transform {
        generation: 0,
        flags,
        rot: Matrix3 { rows: [v(0.0, -1.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0)] },
        trans_scale: [10.0, 20.0, 30.0, 2.0],
    }
}

/// The mode switch in point transformation: 0 copies the points, 1 translates, 2 scales, 3 scales and translates, 4 rotates, 5 rotates and translates. Any other value applies all three operations.
#[test]
fn transform_point_follows_the_kind_byte() {
    let p = v(1.0, 2.0, 3.0);
    let cases = [
        (0, v(1.0, 2.0, 3.0)),
        (1, v(11.0, 22.0, 33.0)),
        (2, v(2.0, 4.0, 6.0)),
        (3, v(12.0, 24.0, 36.0)),
        (4, v(-2.0, 1.0, 3.0)),
        (5, v(8.0, 21.0, 33.0)),
        (9, v(6.0, 22.0, 36.0)),
    ];
    for (kind, want) in cases {
        assert_eq!(sample(kind).transform_point(p), want, "kind {kind}");
    }
}

/// `TransformPoints` writes the first `n` points only; n <= 0 writes nothing, and src may be dst.
#[test]
fn transform_points_writes_the_first_n() {
    let t = sample(1);
    let src = [v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)];
    let mut dst = [v(-1.0, -1.0, -1.0); 2];
    t.transform_points(&src, &mut dst, 1);
    assert_eq!(dst, [v(10.0, 20.0, 30.0), v(-1.0, -1.0, -1.0)]);
    t.transform_points(&src, &mut dst, -3);
    assert_eq!(dst[1], v(-1.0, -1.0, -1.0));
    let mut pts = src;
    t.transform_points_in_place(&mut pts, 2);
    assert_eq!(pts, [v(10.0, 20.0, 30.0), v(11.0, 21.0, 31.0)]);
}

/// Assignment bumps the destination's `generation` counter (wraps around) and never reads the
/// source's; it copies the rest, the kind byte included.
#[test]
fn assign_bumps_the_destination_counter() {
    let mut dst = Transform { generation: 255, ..Transform::default() };
    let mut src = sample(5);
    src.generation = 7;
    dst.assign(&src);
    assert_eq!(dst.generation, 0);
    assert_eq!((dst.flags, dst.rot, dst.trans_scale), (src.flags, src.rot, src.trans_scale));
}

/// operator*=: a kind-0 right side is a no-op; a kind-0 left side is operator=; otherwise the
/// translation goes through the old rotation and scale, scales multiply and kinds OR.
#[test]
fn mul_assign_composes_left_to_right() {
    let mut a = sample(3);
    let before = a.clone();
    a.mul_assign(&Transform::default());
    assert_eq!(a, before);

    let mut empty = Transform { generation: 4, ..Transform::default() };
    empty.mul_assign(&sample(5));
    assert_eq!((empty.generation, empty.flags, empty.trans_scale), (5, 5, sample(5).trans_scale));

    let mut a = Transform { flags: 3, rot: identity(), trans_scale: [1.0, 2.0, 3.0, 2.0], ..Transform::default() };
    let rhs = sample(4);
    let rhs = Transform { trans_scale: [1.0, 0.0, 0.0, 3.0], ..rhs };
    a.mul_assign(&rhs);
    assert_eq!(a.trans_scale, [3.0, 2.0, 3.0, 6.0]);
    assert_eq!(a.rot, rhs.rot);
    assert_eq!((a.flags, a.generation), (7, 1));
}

/// Rotate: `rot = rot * R` with the half angle `angle * -0.5`, so a quarter turn about +Z maps
/// +X to +Y under `TransformPoints`; kind |= 4, counter bumped, translation and scale untouched.
#[test]
fn rotate_quarter_turn_about_z() {
    let mut t = Transform { flags: 1, rot: identity(), trans_scale: [5.0, 6.0, 7.0, 2.0], ..Transform::default() };
    t.rotate(&v(0.0, 0.0, 3.0), std::f32::consts::FRAC_PI_2);
    assert_eq!((t.flags, t.generation, t.trans_scale), (5, 1, [5.0, 6.0, 7.0, 2.0]));
    let want = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    for (row, w) in t.rot.rows.iter().zip(want) {
        for (got, w) in [row.x, row.y, row.z].into_iter().zip(w) {
            assert!((got - w).abs() < 1e-6, "{:?}", t.rot);
        }
    }
}
