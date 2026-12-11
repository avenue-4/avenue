//! This test code exists only in Avenue: it checks the port camera optics fixes (facade-correct
//! rotation switching, adaptive near plane, telephoto field of view, terrain clearance).

use super::*;

const DEG: f64 = std::f64::consts::PI / 180.0;

/// Behaviour: for every yaw the rotation `rotation_of_yaw` picks has both camera-facing facades in its mesh.
/// Why: a 3D rotation only models the two facades its authored view sees (arc `[yaw_r - 22.5, yaw_r + 67.5]`);
/// a facade missing from the mesh shows as a hollow building.
#[test]
fn rotation_choice_never_misses_a_visible_facade() {
    let mut yaw_deg = 0.0f64;
    while yaw_deg < 360.0 {
        let yaw = (yaw_deg * DEG) as f32;
        let r = rotation_of_yaw(yaw);
        let mesh = rotation_facade_normals(r);
        for k in 0..4 {
            let n = rotation_facade_normals(k)[0];
            let visible = (f64::from(yaw) - f64::from(n)).cos() > 1e-4;
            let in_mesh = mesh.iter().any(|m| (wrap_pi(f64::from(*m) - f64::from(n))).abs() < 1e-4);
            assert!(!visible || in_mesh, "yaw {yaw_deg}: facade {k} is visible but rotation {r} lacks it");
        }
        yaw_deg += 0.5;
    }
}

/// Behaviour: the rotation switches exactly at the facade normals (yaw_r - 22.5 and yaw_r + 67.5).
#[test]
fn rotation_switches_at_the_face_normal() {
    for r in 0..4 {
        let lo = f64::from(classic_yaw(r)) - 22.5 * DEG;
        let hi = f64::from(classic_yaw(r)) + 67.5 * DEG;
        assert_eq!(rotation_of_yaw((lo + 0.2 * DEG) as f32), r);
        assert_eq!(rotation_of_yaw((hi - 0.2 * DEG) as f32), r);
        assert_eq!(rotation_of_yaw((lo - 0.2 * DEG) as f32), (r + 3) % 4);
        assert_eq!(rotation_of_yaw((hi + 0.2 * DEG) as f32), (r + 1) % 4);
    }
}

/// Behaviour: with the live hysteresis a visible facade is only ever missing by a sliver (the deadzone), orbiting both ways.
#[test]
fn hysteresis_keeps_missing_facade_within_the_deadzone() {
    let mut s = FreeCameraState::new();
    let dz = f64::from(s.hysteresis().yaw_deg);
    assert!((3.0..=5.0).contains(&dz), "default deadzone {dz} is not 3..5 degrees");
    for dir in [1.0f64, -1.0] {
        let mut yaw = 0.0f64;
        for _ in 0..2880 {
            yaw += dir * 0.25 * DEG;
            assert!(s.set_pose(FreeCameraPose { yaw: yaw as f32, ..s.pose() }));
            s.update_bucket();
            let r = s.bucket().1;
            let mesh = rotation_facade_normals(r);
            for k in 0..4 {
                let n = rotation_facade_normals(k)[0];
                let cos = (f64::from(s.pose().yaw) - f64::from(n)).cos();
                let in_mesh = mesh.iter().any(|m| wrap_pi(f64::from(*m) - f64::from(n)).abs() < 1e-4);
                assert!(
                    in_mesh || cos <= (dz + 0.5).to_radians().sin(),
                    "yaw {} facade {k} missing (cos {cos})",
                    yaw / DEG
                );
            }
        }
    }
}

/// Behaviour: the near plane grows with the eye distance (1 m close up, up to 40 m far away) and never passes half the distance.
#[test]
fn adaptive_near_scales_with_distance() {
    let mut s = FreeCameraState::new();
    let mut last = 0.0;
    for d in [20.0f32, 50.0, 100.0, 400.0, 1000.0, 2000.0, 2400.0] {
        s.set_limits(FreeCameraLimits { dist_max: 5000.0, ..s.limits() });
        s.set_telephoto(false);
        assert!(s.set_pose(FreeCameraPose { distance: d, ..s.pose() }));
        let n = s.effective_near();
        assert!(n >= last, "near not monotonic at {d}");
        assert!((1.0..=40.0).contains(&n) && n <= 0.5 * d);
        assert!((n - (0.02 * d).clamp(1.0, 40.0)).abs() < 1e-4, "d {d} near {n}");
        last = n;
    }
    assert_eq!(s.effective_near(), 40.0);
    // far/near improves 20x or more from 2000 m.
    assert!(16384.0 / s.effective_near() < 16384.0 / 1.0 / 20.0);
    // The projection really uses it.
    let m = s.projection_matrix();
    let (n, f) = (40.0f64, f64::from(s.effective_far()));
    assert!((f64::from(m[10]) - (f + n) / (n - f)).abs() < 1e-6);
}

/// Behaviour: an explicit near smaller than 1 m is respected while closer than 50 m; a larger one always wins.
#[test]
fn adaptive_near_respects_explicit_lens_near() {
    let mut s = FreeCameraState::new();
    s.set_telephoto(false);
    assert!(s.set_lens(FreeCameraLens { fov_y_deg: 45.0, near: 0.3, far: 16384.0 }));
    assert!(s.set_pose(FreeCameraPose { distance: 30.0, ..s.pose() }));
    assert!((s.effective_near() - 0.3).abs() < 1e-6);
    assert!(s.set_lens(FreeCameraLens { fov_y_deg: 45.0, near: 90.0, far: 16384.0 }));
    assert!(s.set_pose(FreeCameraPose { distance: 400.0, ..s.pose() }));
    assert!(s.effective_near() <= 0.5 * 400.0 && s.effective_near() >= 8.0);
}

/// Behaviour: the telephoto curve narrows the field of view as the pitch drops, never widens it, and is the lens at 50 degrees and above.
#[test]
fn telephoto_fov_is_monotonic() {
    let mut last = 0.0;
    for i in 0..=900 {
        let pitch = i as f32 * 0.1;
        let f = effective_fov_deg(45.0, pitch);
        assert!(f >= last - 1e-5 && f <= 45.0 + 1e-5, "pitch {pitch} fov {f}");
        last = f;
    }
    assert_eq!(effective_fov_deg(45.0, 10.0), 22.0);
    assert_eq!(effective_fov_deg(45.0, 20.0), 22.0);
    assert_eq!(effective_fov_deg(45.0, 50.0), 45.0);
    assert_eq!(effective_fov_deg(45.0, 80.0), 45.0);
    // A lens already narrower than the telephoto never widens.
    assert_eq!(effective_fov_deg(18.0, 10.0), 18.0);
}

/// Behaviour: the distance compensation keeps the ground height framed at the target while the field of view narrows.
#[test]
fn telephoto_preserves_framing() {
    let mut s = FreeCameraState::new();
    assert!(s.telephoto(), "the telephoto is on by default");
    for pitch in [12.0f32, 20.0, 30.0, 40.0, 50.0, 70.0] {
        assert!(s.set_limits(FreeCameraLimits { pitch_min_deg: 5.0, ..s.limits() }));
        assert!(s.set_pose(FreeCameraPose { distance: 400.0, pitch: pitch.to_radians(), ..s.pose() }));
        let eff = f64::from(s.effective_fov_deg());
        let framed = s.eye_distance() * (eff.to_radians() * 0.5).tan();
        let base = 400.0 * (f64::from(s.lens().fov_y_deg).to_radians() * 0.5).tan();
        assert!((framed - base).abs() < 1e-6 * base, "pitch {pitch}: {framed} vs {base}");
        // The eye really is eye_distance from the target.
        let (e, t) = (s.eye(), s.pose().target);
        let d = (0..3).map(|i| f64::from(e[i] - t[i]).powi(2)).sum::<f64>().sqrt();
        assert!((d - s.eye_distance()).abs() < 1e-2);
    }
}

/// Behaviour: switched off, the pose and lens are used as given.
#[test]
fn telephoto_off_is_identity() {
    let mut s = FreeCameraState::new();
    s.set_telephoto(false);
    assert!(s.set_limits(FreeCameraLimits { pitch_min_deg: 5.0, ..s.limits() }));
    assert!(s.set_pose(FreeCameraPose { distance: 300.0, pitch: 10f32.to_radians(), ..s.pose() }));
    assert_eq!(s.effective_fov_deg(), 45.0);
    assert_eq!(s.eye_distance(), 300.0);
    let sy = 1.0 / (22.5f64.to_radians()).tan();
    assert!((f64::from(s.projection_matrix()[5]) - sy).abs() < 1e-5);
}

/// Behaviour: the lens accepts a 15 degree field of view for skyline shots.
#[test]
fn lens_accepts_fifteen_degrees() {
    let mut s = FreeCameraState::new();
    assert!(s.set_lens(FreeCameraLens { fov_y_deg: 15.0, near: 1.0, far: 9000.0 }));
    assert_eq!(s.lens().fov_y_deg, 15.0);
    assert!(s.set_lens(FreeCameraLens { fov_y_deg: 5.0, near: 1.0, far: 9000.0 }));
    assert_eq!(s.lens().fov_y_deg, 15.0);
}

fn hill(x: f32, z: f32) -> f32 {
    // A 90 m hill centred 100 m in front of the target, 120 m wide.
    let (dx, dz) = (x - 100.0, z - 0.0);
    90.0 * (-(dx * dx + dz * dz) / (2.0 * 120.0 * 120.0)).exp()
}

/// Behaviour: the eye never ends below the terrain plus the clearance, and an eye already clear is left alone.
#[test]
fn eye_is_clamped_above_the_terrain() {
    let mut s = FreeCameraState::new();
    assert_eq!(s.ground_clearance(), 5.0);
    assert!(s.set_limits(FreeCameraLimits { pitch_min_deg: 5.0, ..s.limits() }));
    s.set_telephoto(false);
    // Camera 200 m west of the target at pitch 8 degrees: the eye sits at x = -200 (flat there), so
    // look from the far side, where the eye is over the hill.
    let pose =
        FreeCameraPose { target: [-100.0, 0.0, 0.0], distance: 200.0, yaw: 0.0, pitch: 8f32.to_radians(), roll: 0.0 };
    assert!(s.set_pose(pose));
    let e = s.eye();
    assert!(e[1] < hill(e[0], e[2]) + 5.0, "the test eye must start inside the hill");
    assert!(s.clamp_eye_above_terrain(&hill));
    let e = s.eye();
    assert!(e[1] >= hill(e[0], e[2]) + 5.0 - 1e-3, "eye {e:?} under the hill {}", hill(e[0], e[2]));
    // Idempotent and no change over flat ground.
    let before = s.pose();
    assert!(!s.clamp_eye_above_terrain(&hill));
    assert_eq!(s.pose(), before);
    let mut flat = FreeCameraState::new();
    let p = flat.pose();
    assert!(!flat.clamp_eye_above_terrain(&|_, _| 0.0));
    assert_eq!(flat.pose(), p);
}

/// Behaviour: a cliff too tall for any pitch lifts the whole camera instead of leaving the eye underground.
#[test]
fn eye_clamp_lifts_the_camera_when_pitch_is_not_enough() {
    let mut s = FreeCameraState::new();
    s.set_telephoto(false);
    assert!(s.set_pose(FreeCameraPose { distance: 100.0, pitch: 15f32.to_radians(), ..s.pose() }));
    assert!(s.clamp_eye_above_terrain(&|_, _| 500.0));
    assert!(s.eye()[1] >= 505.0 - 1e-2);
}
