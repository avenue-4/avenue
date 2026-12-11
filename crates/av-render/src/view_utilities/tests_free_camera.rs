//! This test code exists only in Avenue: the free camera's horizon-safe ground queries and its view-space coherence.

use super::*;
use crate::free_camera::{FreeCameraLimits, FreeCameraPose, FreeCameraState};

const VP: [f32; 4] = [0.0, 0.0, 1280.0, 720.0];

fn low_pitch_camera(pitch_deg: f32, telephoto: bool) -> FreeCameraState {
    let mut s = FreeCameraState::new();
    assert!(s.set_aspect(VP[2] / VP[3]));
    assert!(s.set_limits(FreeCameraLimits { pitch_min_deg: 5.0, ..s.limits() }));
    s.set_telephoto(telephoto);
    let pose = FreeCameraPose {
        target: [512.0, 0.0, 512.0],
        distance: 400.0,
        yaw: 0.6,
        pitch: pitch_deg.to_radians(),
        roll: 0.0,
    };
    assert!(s.set_pose(pose));
    s
}

fn view_utilities_for(s: &FreeCameraState, slab_top: f32) -> ViewUtilities {
    let mut vu = ViewUtilities::new();
    vu.viewport_width = VP[2] as i32;
    vu.viewport_height = VP[3] as i32;
    vu.city_width = 4096.0;
    vu.city_depth = 4096.0;
    vu.set_free_frustum(Some(s.frustum()));
    vu.set_port_camera(Some(s.view_proj()), [0.0, slab_top]);
    vu
}

fn hit(vu: &ViewUtilities, s: &FreeCameraState, x: i32, y: i32) -> [f32; 3] {
    let mut out = [f32::NAN; 3];
    vu.get_viewport_point_intersection_with_ground_plane_with(x, y, &mut out, |x, y, o, d| {
        let (ro, rd) = s.viewport_ray(x as f32, y as f32, VP).unwrap();
        *o = ro;
        *d = rd;
        true
    });
    out
}

/// Behaviour: at pitch 10 / FOV 45 the top rows of the view point above the horizon; their ground
/// hit is a finite point on the far ring in front of the eye, and the rows below the horizon keep
/// the exact ground intersection.
/// Why: `t = -oy / dy` is negative (a point behind the eye) or infinite for those rays, and it
/// inverted the visible-ground rectangle.
#[test]
fn ground_hit_above_the_horizon_is_finite_and_ahead() {
    let s = low_pitch_camera(10.0, false);
    let vu = view_utilities_for(&s, 300.0);
    let (eye, fwd) = (s.eye(), s.basis().forward);
    let far = vu.free_far_distance().unwrap();
    assert!((far - s.effective_far()).abs() < 1.0, "far {far}");
    for x in [0, 640, 1280] {
        for y in [0, 100, 300] {
            let p = hit(&vu, &s, x, y);
            assert!(p.iter().all(|v| v.is_finite()), "({x},{y}) -> {p:?}");
            assert_eq!(p[1], 0.0);
            let ahead = (p[0] - eye[0]) * fwd[0] + (p[2] - eye[2]) * fwd[2];
            assert!(ahead > 0.0, "({x},{y}) behind the eye: {p:?}");
            let dist = (p[0] - eye[0]).hypot(p[2] - eye[2]);
            assert!(dist <= far * 1.001, "({x},{y}) beyond the far ring: {dist}");
        }
    }
    // Below the horizon the hit is the exact ground point.
    let p = hit(&vu, &s, 640, 700);
    let (o, d) = s.viewport_ray(640.0, 700.0, VP).unwrap();
    let t = -o[1] / d[1];
    assert!(t > 0.0);
    for i in 0..3 {
        assert!((p[i] - (o[i] + d[i] * t)).abs() < 1e-2, "axis {i}: {p:?}");
    }
}

/// Behaviour: the original arithmetic stays untouched without the free camera (Classic and Orthographic).
#[test]
fn ground_hit_without_free_camera_is_the_original_formula() {
    let vu = ViewUtilities::new();
    let mut out = [0.0f32; 3];
    vu.get_viewport_point_intersection_with_ground_plane_with(0, 0, &mut out, |_, _, o, d| {
        *o = [10.0, 5.0, 20.0];
        *d = [0.0, 1.0, 1.0];
        true
    });
    assert_eq!(out, [10.0, 0.0, 15.0], "the original gives the point behind the eye");
    let mut out = [0.0f32; 3];
    vu.get_viewport_point_intersection_with_ground_plane_with(0, 0, &mut out, |_, _, o, d| {
        *o = [10.0, 5.0, 20.0];
        *d = [1.0, 0.0, 0.0];
        true
    });
    assert!(out[0].is_infinite() || out[0].is_nan(), "{out:?}");
}

/// Behaviour: for pitch 10 / FOV 45 the visible rectangle is finite, non-inverted and contains the
/// target and the ground the lower half of the screen sees.
#[test]
fn visible_rectangle_is_conservative_at_low_pitch() {
    let s = low_pitch_camera(10.0, false);
    let mut vu = view_utilities_for(&s, 300.0);
    let (mut mid_min, mut mid_max, mut cmin, mut cmax) = ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]);
    let probe = |vu: &mut ViewUtilities, a: &mut [f32; 3], b: &mut [f32; 3], c: &mut [f32; 3], d: &mut [f32; 3]| {
        vu.get_ground_plane_visible_area_rectangle_with(Some(a), Some(b), Some(c), Some(d), |vu, x, y, o| {
            *o = hit(vu, &s, x, y);
        });
    };
    probe(&mut vu, &mut mid_min, &mut mid_max, &mut cmin, &mut cmax);
    for v in [mid_min, mid_max, cmin, cmax] {
        assert!(v.iter().all(|c| c.is_finite()), "{v:?}");
    }
    assert!(cmin[0] < cmax[0] && cmin[2] < cmax[2], "inverted: {cmin:?} {cmax:?}");
    assert!(cmin[0] <= 512.0 && cmax[0] >= 512.0 && cmin[2] <= 512.0 && cmax[2] >= 512.0, "target outside");
    for (x, y) in [(0, 719), (1279, 719), (0, 450), (1279, 450), (640, 400)] {
        let p = hit(&vu, &s, x, y);
        assert!(p[0] >= cmin[0] && p[0] <= cmax[0] && p[2] >= cmin[2] && p[2] <= cmax[2], "({x},{y}) {p:?} outside");
    }
    // Without the port camera the four horizon-safe hits still give a finite rectangle.
    let mut bare = ViewUtilities::new();
    bare.viewport_width = VP[2] as i32;
    bare.viewport_height = VP[3] as i32;
    bare.set_free_frustum(Some(s.frustum()));
    probe(&mut bare, &mut mid_min, &mut mid_max, &mut cmin, &mut cmax);
    assert!(cmin.iter().chain(&cmax).all(|c| c.is_finite()));
    assert!(cmin[0] < cmax[0] && cmin[2] < cmax[2]);
}

/// Behaviour: with the free camera installed, the view-space projection and the viewport depth use
/// its axes: the view coordinates equal the camera's right/up/forward components, so the depth sort
/// key orders points by eye-space depth.
/// Why: they used the classic ortho yaw/pitch of the committed zoom and rotation.
#[test]
fn view_projection_follows_the_free_camera_axes() {
    for (yaw, pitch) in [(0.6f32, 10.0f32), (2.9, 35.0), (5.0, 60.0)] {
        let mut s = low_pitch_camera(pitch, false);
        assert!(s.set_pose(FreeCameraPose { yaw, ..s.pose() }));
        let vu = view_utilities_for(&s, 300.0);
        let b = s.basis();
        for q in [[600.0f32, 3.0, 480.0], [400.0, 40.0, 700.0], [512.0, 0.0, 512.0]] {
            let d = [0, 1, 2].map(|i| f64::from(q[i]) - f64::from(b.eye[i]));
            let dot = |a: [f32; 3]| (0..3).map(|i| d[i] * f64::from(a[i])).sum::<f64>();
            let mut p = q;
            vu.project_point_to_view_coordinates(&mut p);
            assert!((f64::from(p[0].abs()) - dot(b.right).abs()).abs() < 0.05, "x {p:?} vs {}", dot(b.right));
            assert!((f64::from(p[1].abs()) - dot(b.up).abs()).abs() < 0.05, "y {p:?} vs {}", dot(b.up));
            assert!((f64::from(p[2].abs()) - dot(b.forward).abs()).abs() < 0.05, "z {p:?} vs {}", dot(b.forward));
        }
        // Farther along the view direction sorts monotonically in the same direction.
        let along = |t: f32| [0, 1, 2].map(|i| b.eye[i] + b.forward[i] * t);
        let z = |t: f32| {
            let mut p = along(t);
            vu.project_point_to_view_coordinates(&mut p);
            p[2]
        };
        let sign = (z(300.0) - z(100.0)).signum();
        assert!((z(900.0) - z(300.0)).signum() == sign && (z(300.0) - z(100.0)).abs() > 100.0);
    }
}
