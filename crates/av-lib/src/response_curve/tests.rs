use super::*;

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn test_empty_curve() {
    let curve = ResponseCurve::new();
    assert_eq!(curve.get_output_value(5.0), 0.0);
    assert!(curve.get_max_input_value().is_none());
}

#[test]
fn test_single_point() {
    let mut curve = ResponseCurve::new();
    curve.set_data(&[CurveControlPoint { x: 10.0, y: 50.0 }]);
    assert!(approx_eq(curve.get_output_value(0.0), 50.0));
    assert!(approx_eq(curve.get_output_value(10.0), 50.0));
    assert!(approx_eq(curve.get_output_value(100.0), 50.0));
}

#[test]
fn test_two_points_linear() {
    let mut curve = ResponseCurve::new();
    curve.set_data(&[CurveControlPoint { x: 0.0, y: 0.0 }, CurveControlPoint { x: 10.0, y: 100.0 }]);
    // Before first point: clamp to first output
    assert!(approx_eq(curve.get_output_value(-5.0), 0.0));
    // At first point
    assert!(approx_eq(curve.get_output_value(0.0), 0.0));
    // Midpoint
    assert!(approx_eq(curve.get_output_value(5.0), 50.0));
    // At last point
    assert!(approx_eq(curve.get_output_value(10.0), 100.0));
    // After last point: clamp to last output
    assert!(approx_eq(curve.get_output_value(20.0), 100.0));
}

#[test]
fn test_three_points_piecewise() {
    let mut curve = ResponseCurve::new();
    curve.set_data(&[
        CurveControlPoint { x: 0.0, y: 0.0 },
        CurveControlPoint { x: 5.0, y: 100.0 },
        CurveControlPoint { x: 10.0, y: 50.0 },
    ]);
    // First segment: 0→5 maps 0→100 (slope 20)
    assert!(approx_eq(curve.get_output_value(2.5), 50.0));
    // Second segment: 5→10 maps 100→50 (slope -10)
    assert!(approx_eq(curve.get_output_value(7.5), 75.0));
}

#[test]
fn test_flat_segment() {
    let mut curve = ResponseCurve::new();
    curve.set_data(&[CurveControlPoint { x: 0.0, y: 50.0 }, CurveControlPoint { x: 10.0, y: 50.0 }]);
    assert!(approx_eq(curve.get_output_value(5.0), 50.0));
}

#[test]
fn test_get_max_min_input() {
    let mut curve = ResponseCurve::new();
    curve.set_data(&[
        CurveControlPoint { x: -10.0, y: 0.0 },
        CurveControlPoint { x: 0.0, y: 50.0 },
        CurveControlPoint { x: 20.0, y: 100.0 },
    ]);
    assert!(approx_eq(curve.get_max_input_value().unwrap(), 20.0));
    assert!(approx_eq(curve.get_min_input_value().unwrap(), -10.0));
}

#[test]
fn test_roundtrip_points() {
    let points = vec![
        CurveControlPoint { x: 0.0, y: 0.0 },
        CurveControlPoint { x: 5.0, y: 25.0 },
        CurveControlPoint { x: 10.0, y: 100.0 },
    ];
    let mut curve = ResponseCurve::new();
    curve.set_data(&points);
    let recovered = curve.get_points();
    assert_eq!(recovered.len(), 3);
    for (a, b) in recovered.iter().zip(points.iter()) {
        assert!(approx_eq(a.x, b.x));
        assert!(approx_eq(a.y, b.y));
    }
}

#[test]
fn test_many_points_binary_search() {
    let mut points = Vec::new();
    for i in 0..100 {
        points.push(CurveControlPoint { x: i.to_f32_lossy(), y: (i * i).to_f32_lossy() });
    }
    let mut curve = ResponseCurve::new();
    curve.set_data(&points);

    // Spot-check some interpolated values
    // Between point 10 (y=100) and point 11 (y=121): midpoint should be ~110.5
    let v = curve.get_output_value(10.5);
    assert!(approx_eq(v, 110.5));

    // Clamp beyond range
    assert!(approx_eq(curve.get_output_value(-1.0), 0.0));
    assert!(approx_eq(curve.get_output_value(999.0), 9801.0));
}

#[test]
fn degenerate_segment_is_dropped_not_flattened() {
    // With dy = 1 the segment needs dx > 1e-10; dx = 1e-12 fails, so the second point is dropped
    // instead of being kept with slope 0.
    let points = [
        CurveControlPoint { x: 0.0, y: 0.0 },
        CurveControlPoint { x: 1e-12, y: 1.0 },
        CurveControlPoint { x: 10.0, y: 2.0 },
    ];
    let mut curve = ResponseCurve::new();
    assert!(curve.set_data(&points));
    assert_eq!(curve.get_points().len(), 2);
}

#[test]
fn decreasing_input_with_negative_dy_is_dropped() {
    // Signed comparison: dx = -1 is not greater than dy * 1e-10 = -1e-10, so the point is dropped.
    let points = [CurveControlPoint { x: 1.0, y: 0.0 }, CurveControlPoint { x: 0.0, y: -1.0 }];
    let mut curve = ResponseCurve::new();
    assert!(curve.set_data(&points));
    assert_eq!(curve.get_points().len(), 1);
}
