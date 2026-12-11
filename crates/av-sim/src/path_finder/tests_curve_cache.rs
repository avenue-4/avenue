use super::*;

fn reference(x: f32) -> f32 {
    crate::traffic_simulator::CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| {
        let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
            c.borrow().data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
        let mut lc = ::av_lib::response_curve::ResponseCurve::new();
        lc.set_data(&pts);
        lc.get_output_value(x)
    })
}

fn set(pts: &[(f32, f32)]) {
    let v: Vec<_> = pts.iter().map(|&(x, y)| ::av_lib::response_curve::CurveControlPoint { x, y }).collect();
    crate::traffic_simulator::CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| {
        let _ = &v;
        let pts: Vec<GridPoint<f32>> = pts.iter().map(|&(x, y)| GridPoint { x, y }).collect();
        c.borrow_mut().set_response_curve_data(&pts);
    });
}

fn sweep() {
    for i in -20..=400 {
        let x = i.to_f32_lossy() * 0.0137;
        assert_eq!(congestion_to_inverse_speed(x).to_bits(), reference(x).to_bits(), "x={x}");
    }
}

#[test]
fn cached_curve_matches_fresh_build_and_follows_reloads() {
    set(&[(0.0, 1.0), (0.5, 1.5), (1.0, 4.0), (3.0, 9.0)]);
    sweep();
    set(&[(0.0, 2.0), (2.0, 3.0)]);
    sweep();
    set(&[(1.0, 7.0)]);
    sweep();
    set(&[]);
    sweep();
}
