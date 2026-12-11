//! This test code exists only in Avenue: the free camera's terrain clearance and optics as the control applies them.
use super::*;

/// Behaviour: with a terrain height query installed, the control keeps the free camera's eye above
/// the ground plus the clearance (pitch 8 degrees, 200 m out, over a 90 m hill), and the clip
/// distances and members follow the optics in force.
/// Why: an eye inside a hill showed a blank screen.
#[test]
fn free_camera_eye_clears_the_terrain() {
    let hill = |x: f32, z: f32| {
        let (dx, dz) = (x - 100.0, z);
        90.0 * (-(dx * dx + dz * dz) / (2.0 * 120.0 * 120.0)).exp()
    };
    let cc = CameraControlImpl::new();
    assert!(cc.set_camera_mode(CameraMode::Free));
    assert!(cc.set_free_limits(FreeCameraLimits { pitch_min_deg: 5.0, ..cc.free_camera_state().limits() }));
    cc.set_free_telephoto(false);
    let pose =
        FreeCameraPose { target: [-100.0, 0.0, 0.0], distance: 200.0, yaw: 0.0, pitch: 8f32.to_radians(), roll: 0.0 };
    assert!(cc.set_free_pose(pose));
    let low = cc.camera_position.get();
    assert!(low[1] < hill(low[0], low[2]) + 5.0, "no query yet: the eye is inside the hill");
    cc.set_terrain_height_query(Some(Rc::new(hill)));
    let e = cc.camera_position.get();
    assert!(e[1] >= hill(e[0], e[2]) + 5.0 - 1e-3, "eye {e:?} under the hill");
    assert!(cc.free_pose().pitch > pose.pitch, "the pitch rose over the hill");
    // Any later pose is clamped too.
    assert!(cc.set_free_pose(pose));
    let e = cc.camera_position.get();
    assert!(e[1] >= hill(e[0], e[2]) + 5.0 - 1e-3);
    // The clearance is adjustable and validated.
    assert!(!cc.set_free_ground_clearance(-1.0));
    assert!(cc.set_free_ground_clearance(20.0));
    let e = cc.camera_position.get();
    assert!(e[1] >= hill(e[0], e[2]) + 20.0 - 1e-3);
    // Removing the query leaves the pose where the user puts it.
    cc.set_terrain_height_query(None);
    assert!(cc.set_free_pose(pose));
    assert!((cc.free_pose().pitch - pose.pitch).abs() < 1e-6);
}

/// Behaviour: the near clip distance follows the adaptive near and Classic never sees it.
#[test]
fn free_camera_clip_distances_follow_the_adaptive_near() {
    let cc = CameraControlImpl::new();
    assert!(cc.set_camera_mode(CameraMode::Free));
    cc.set_free_telephoto(false);
    assert!(cc.set_free_limits(FreeCameraLimits { dist_max: 5000.0, ..cc.free_camera_state().limits() }));
    let pose = FreeCameraPose { distance: 2000.0, ..cc.free_pose() };
    assert!(cc.set_free_pose(pose));
    assert_eq!(cc.near_clip_distance.get(), 40.0);
    assert!(cc.set_free_pose(FreeCameraPose { distance: 100.0, ..pose }));
    assert_eq!(cc.near_clip_distance.get(), 2.0);
}
