use super::*;

#[test]
fn test_bezier_endpoints() {
    let pts = [Vector2::new(0.0, 0.0), Vector2::new(1.0, 2.0), Vector2::new(3.0, 2.0), Vector2::new(4.0, 0.0)];
    let start = eval_bezier(&pts, 0.0);
    let end = eval_bezier(&pts, 1.0);
    assert!((start.x - 0.0).abs() < 1e-6);
    assert!((end.x - 4.0).abs() < 1e-6);
}

#[test]
fn test_rect_union() {
    let a = Rect::new(0, 0, 10, 10);
    let b = Rect::new(5, 5, 20, 20);
    let u = a.union_rect(&b);
    assert_eq!(u, Rect::new(0, 0, 20, 20));
}

#[test]
fn test_vector3_cross() {
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let z = x.cross(&y);
    assert!((z.x).abs() < 1e-6);
    assert!((z.y).abs() < 1e-6);
    assert!((z.z - 1.0).abs() < 1e-6);
}

/// `length` is the Euclidean norm and `length_squared` its square, without the root.
#[test]
fn vector2_length_and_length_squared() {
    let v = Vector2::new(3.0, 4.0);
    assert_eq!(v.length(), 5.0);
    assert_eq!(v.length_squared(), 25.0);
    assert_eq!(Vector2::new(-3.0, -4.0).length(), 5.0);
    assert_eq!(Vector2::default(), Vector2::new(0.0, 0.0));
    assert_eq!(Vector2::default().length(), 0.0);
}

/// Normalizing divides each component by the length; a zero vector is returned unchanged
/// (including the sign of a negative zero) rather than producing NaN.
#[test]
fn vector2_normalize_unit_and_zero() {
    let n = Vector2::new(3.0, 4.0).normalize();
    assert_eq!(n, Vector2::new(0.6, 0.8));
    assert!((n.length() - 1.0).abs() < 1e-6);
    let z = Vector2::new(-0.0, 0.0).normalize();
    assert!(z.x == 0.0 && z.x.is_sign_negative());
    assert!(z.y == 0.0 && z.y.is_sign_positive());
}

/// Normalization has no guard for non-finite input: a NaN component makes every component NaN,
/// and an infinite component gives NaN on that axis (inf / inf) and zero on the finite one.
#[test]
fn vector2_normalize_non_finite() {
    let n = Vector2::new(f32::NAN, 1.0).normalize();
    assert!(n.x.is_nan() && n.y.is_nan());
    let i = Vector2::new(f32::INFINITY, 2.0).normalize();
    assert!(i.x.is_nan());
    assert_eq!(i.y, 0.0);
}

/// Dot product and the component-wise operators.
#[test]
fn vector2_dot_and_operators() {
    let a = Vector2::new(1.5, -2.0);
    let b = Vector2::new(4.0, 0.5);
    assert_eq!(a.dot(&b), 5.0);
    assert_eq!(a.dot(&b), b.dot(&a));
    assert_eq!(Vector2::new(1.0, 0.0).dot(&Vector2::new(0.0, 1.0)), 0.0);
    assert_eq!(a + b, Vector2::new(5.5, -1.5));
    assert_eq!(a - b, Vector2::new(-2.5, -2.5));
    assert_eq!(a * 2.0, Vector2::new(3.0, -4.0));
    assert_eq!(a * 0.0, Vector2::new(0.0, -0.0));
}

#[test]
fn vector3_length_and_length_squared() {
    let v = Vector3::new(1.0, 2.0, 2.0);
    assert_eq!(v.length(), 3.0);
    assert_eq!(v.length_squared(), 9.0);
    assert_eq!(Vector3::new(0.0, -5.0, 0.0).length(), 5.0);
    assert_eq!(Vector3::default(), Vector3::new(0.0, 0.0, 0.0));
}

/// Normalizing a 3D vector gives a unit vector in the same direction; the zero vector is kept.
#[test]
fn vector3_normalize_unit_and_zero() {
    assert_eq!(Vector3::new(0.0, 0.0, 5.0).normalize(), Vector3::new(0.0, 0.0, 1.0));
    let n = Vector3::new(2.0, -4.0, 4.0).normalize();
    assert_eq!(n, Vector3::new(2.0 / 6.0, -4.0 / 6.0, 4.0 / 6.0));
    assert!((n.length() - 1.0).abs() < 1e-6);
    assert_eq!(Vector3::default().normalize(), Vector3::default());
    let nan = Vector3::new(f32::NAN, 0.0, 0.0).normalize();
    assert!(nan.x.is_nan() && nan.y.is_nan() && nan.z.is_nan());
}

/// The cross product follows the right-hand rule on the basis vectors, is anti-commutative, is
/// orthogonal to both operands, and is zero for parallel vectors.
#[test]
fn vector3_cross_properties() {
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let z = Vector3::new(0.0, 0.0, 1.0);
    assert_eq!(y.cross(&z), x);
    assert_eq!(z.cross(&x), y);
    assert_eq!(y.cross(&x), Vector3::new(0.0, 0.0, -1.0));
    let a = Vector3::new(1.0, 2.0, 3.0);
    let b = Vector3::new(4.0, 5.0, 6.0);
    let c = a.cross(&b);
    assert_eq!(c, Vector3::new(-3.0, 6.0, -3.0));
    assert_eq!(b.cross(&a), c * -1.0);
    assert_eq!(c.dot(&a), 0.0);
    assert_eq!(c.dot(&b), 0.0);
    assert_eq!(a.cross(&(a * 2.0)), Vector3::new(0.0, 0.0, 0.0));
}

#[test]
fn vector3_dot_and_operators() {
    let a = Vector3::new(1.0, 2.0, 3.0);
    let b = Vector3::new(-1.0, 0.5, 2.0);
    assert_eq!(a.dot(&b), 6.0);
    assert_eq!(a + b, Vector3::new(0.0, 2.5, 5.0));
    assert_eq!(a - b, Vector3::new(2.0, 1.5, 1.0));
    assert_eq!(a * -1.0, Vector3::new(-1.0, -2.0, -3.0));
}

/// Width and height are `right - left` and `bottom - top`; an inverted rect has negative extents.
#[test]
fn rect_width_height() {
    let r = Rect::new(2, 3, 10, 7);
    assert_eq!((r.width(), r.height()), (8, 4));
    assert_eq!(Rect::new(5, 5, 1, 2).width(), -4);
    assert_eq!(Rect::new(5, 5, 1, 2).height(), -3);
    assert_eq!(Rect::default(), Rect::new(0, 0, 0, 0));
}

/// `contains` is half-open: the left and top edges are inside, the right and bottom are not, and
/// an empty or inverted rect contains nothing.
#[test]
fn rect_contains_is_half_open() {
    let r = Rect::new(0, 0, 10, 5);
    assert!(r.contains(0, 0));
    assert!(r.contains(9, 4));
    assert!(!r.contains(10, 0));
    assert!(!r.contains(0, 5));
    assert!(!r.contains(-1, 2));
    assert!(!Rect::new(3, 3, 3, 3).contains(3, 3));
    assert!(!Rect::new(5, 5, 0, 0).contains(2, 2));
}

/// The union is the bounding rect of both, regardless of overlap, and is commutative.
#[test]
fn rect_union_disjoint_and_self() {
    let a = Rect::new(0, 0, 2, 2);
    let b = Rect::new(10, -5, 12, 1);
    assert_eq!(a.union_rect(&b), Rect::new(0, -5, 12, 2));
    assert_eq!(b.union_rect(&a), a.union_rect(&b));
    assert_eq!(a.union_rect(&a), a);
}

/// The intersection is the overlap; rects that only touch along an edge, or do not meet, have
/// none.
#[test]
fn rect_intersect_cases() {
    let a = Rect::new(0, 0, 10, 10);
    assert_eq!(a.intersect(&Rect::new(5, 5, 20, 20)), Some(Rect::new(5, 5, 10, 10)));
    assert_eq!(Rect::new(5, 5, 20, 20).intersect(&a), Some(Rect::new(5, 5, 10, 10)));
    assert_eq!(a.intersect(&Rect::new(2, 3, 4, 5)), Some(Rect::new(2, 3, 4, 5)));
    assert_eq!(a.intersect(&Rect::new(10, 0, 20, 10)), None);
    assert_eq!(a.intersect(&Rect::new(0, 10, 10, 20)), None);
    assert_eq!(a.intersect(&Rect::new(11, 11, 20, 20)), None);
    assert_eq!(a.intersect(&a), Some(a));
}

/// `to_u32` packs alpha in the top byte, then red, green and blue; `from_u32` is its inverse.
#[test]
fn color_argb8_pack_unpack() {
    let c = ColorARGB8::new(0x12, 0x34, 0x56, 0x78);
    assert_eq!(c.to_u32(), 0x1234_5678);
    assert_eq!(ColorARGB8::from_u32(0x1234_5678), c);
    for v in [0u32, 1, 0xff, 0x8000_0000, 0xdead_beef, u32::MAX] {
        assert_eq!(ColorARGB8::from_u32(v).to_u32(), v, "{v:#x}");
    }
    assert_eq!(ColorARGB8::default().to_u32(), 0);
}

/// The named colors are opaque and pack to their usual ARGB values.
#[test]
fn color_constants_pack_to_argb() {
    use colors::*;
    let want = [
        (BLACK, 0xff00_0000u32),
        (WHITE, 0xffff_ffff),
        (RED, 0xffff_0000),
        (GREEN, 0xff00_ff00),
        (BLUE, 0xff00_00ff),
        (CYAN, 0xff00_ffff),
        (YELLOW, 0xffff_ff00),
        (ORANGE, 0xffff_a500),
        (PURPLE, 0xff80_0080),
        (GRAY50, 0xff80_8080),
    ];
    for (c, v) in want {
        assert_eq!(c.a, 255);
        assert_eq!(c.to_u32(), v, "{c:?}");
        assert_eq!(ColorARGB8::from_u32(v), c);
    }
}

/// At t = 0 and t = 1 the curve is exactly the first and last control point, and at t = 0.5 it
/// uses the Bernstein weights 1/8, 3/8, 3/8, 1/8.
#[test]
fn bezier_exact_points() {
    let pts = [Vector2::new(0.0, 0.0), Vector2::new(1.0, 2.0), Vector2::new(3.0, 2.0), Vector2::new(4.0, 0.0)];
    assert_eq!(eval_bezier(&pts, 0.0), pts[0]);
    assert_eq!(eval_bezier(&pts, 1.0), pts[3]);
    assert_eq!(eval_bezier(&pts, 0.5), Vector2::new(2.0, 1.5));
}

/// Evenly spaced collinear control points trace the straight line at constant speed, which shows
/// the weights sum to one.
#[test]
fn bezier_collinear_is_linear() {
    let pts = [Vector2::new(0.0, 0.0), Vector2::new(1.0, 1.0), Vector2::new(2.0, 2.0), Vector2::new(3.0, 3.0)];
    for i in 0..=10 {
        let t = i as f32 / 10.0;
        let p = eval_bezier(&pts, t);
        assert!((p.x - 3.0 * t).abs() < 1e-5, "t={t} x={}", p.x);
        assert!((p.y - p.x).abs() < 1e-6);
    }
}

/// `t` is not clamped: t = 2 extrapolates with weights -1, 6, -12, 8.
#[test]
fn bezier_extrapolates_outside_unit_interval() {
    let pts = [Vector2::new(0.0, 0.0), Vector2::new(1.0, 2.0), Vector2::new(3.0, 2.0), Vector2::new(4.0, 0.0)];
    assert_eq!(eval_bezier(&pts, 2.0), Vector2::new(2.0, -12.0));
    assert!(eval_bezier(&pts, f32::NAN).x.is_nan());
}

/// `lerp` is `a + (b - a) * t`: exact at the ends for integral values, unclamped outside [0, 1],
/// constant when `a == b`, and NaN for a NaN `t`.
#[test]
fn lerp_values() {
    assert_eq!(lerp(0.0, 10.0, 0.5), 5.0);
    assert_eq!(lerp(2.0, 6.0, 0.0), 2.0);
    assert_eq!(lerp(2.0, 6.0, 1.0), 6.0);
    assert_eq!(lerp(0.0, 10.0, 2.0), 20.0);
    assert_eq!(lerp(0.0, 10.0, -1.0), -10.0);
    assert_eq!(lerp(10.0, 0.0, 0.25), 7.5);
    assert_eq!(lerp(3.0, 3.0, 123.0), 3.0);
    assert!(lerp(0.0, 1.0, f32::NAN).is_nan());
}

/// `clamp` returns the bound a value crosses and the value itself otherwise, including at the
/// bounds and for infinities.
#[test]
fn clamp_values() {
    assert_eq!(clamp(-1.0, 0.0, 1.0), 0.0);
    assert_eq!(clamp(2.0, 0.0, 1.0), 1.0);
    assert_eq!(clamp(0.25, 0.0, 1.0), 0.25);
    assert_eq!(clamp(0.0, 0.0, 1.0), 0.0);
    assert_eq!(clamp(1.0, 0.0, 1.0), 1.0);
    assert_eq!(clamp(f32::INFINITY, 0.0, 1.0), 1.0);
    assert_eq!(clamp(f32::NEG_INFINITY, 0.0, 1.0), 0.0);
}

/// Edge cases of the two comparisons: a NaN value fails both and passes through, a NaN bound is
/// ignored, a negative zero is kept, and with inverted bounds the minimum wins whenever the value
/// is below it.
#[test]
fn clamp_nan_and_inverted_bounds() {
    assert!(clamp(f32::NAN, 0.0, 1.0).is_nan());
    assert_eq!(clamp(5.0, f32::NAN, 1.0), 1.0);
    assert_eq!(clamp(-5.0, 0.0, f32::NAN), 0.0);
    assert_eq!(clamp(0.5, f32::NAN, f32::NAN), 0.5);
    let z = clamp(-0.0, 0.0, 1.0);
    assert!(z == 0.0 && z.is_sign_negative());
    assert_eq!(clamp(5.0, 10.0, 0.0), 10.0);
    assert_eq!(clamp(-5.0, 10.0, 0.0), 10.0);
    assert_eq!(clamp(15.0, 10.0, 0.0), 0.0);
}
