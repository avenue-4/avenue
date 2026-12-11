//! Orthographic camera mode (`CameraMode::Orthographic`) with the yaw, pitch and scale taken from an `OrthoCameraPose`. A pose seeded from the classic view must rebuild that view bit for bit, so switching modes never jumps; the smooth zoom must keep the on-screen scale continuous across the classic stages.
use super::*;
use crate::free_camera::{
    ORTHO_PITCH_MAX, ORTHO_PITCH_MIN, ORTHO_ZOOM_MULT_MAX, ORTHO_ZOOM_MULT_MIN, OrthoCameraPose, rotation_of_yaw,
};

fn with_camera() -> (Rc<CameraControlImpl>, Rc<RefCell<::av_scene3d::camera::Camera>>) {
    let cc = CameraControlImpl::new();
    let cam = Rc::new(RefCell::new(::av_scene3d::camera::Camera::new()));
    cam.borrow_mut().set_viewport(1280.0, 720.0);
    *cc.camera.borrow_mut() = Some(cam.clone() as Rc<dyn ControlCamera>);
    cc.viewport_width.set(1280);
    cc.viewport_height.set(720);
    (cc, cam)
}

/// Every field `UpdateCameraZoomAndRotationParams` writes, as bits, and the camera's projection.
fn snapshot(cc: &CameraControlImpl, cam: &RefCell<::av_scene3d::camera::Camera>) -> (Vec<u32>, [f32; 16]) {
    let v = [
        cc.meters_per_pixel.get(),
        cc.pixels_per_meter.get(),
        cc.pitch.get(),
        cc.near_clip_distance.get(),
        cc.far_clip_distance.get(),
        cc.offset_x.get(),
        cc.offset_y.get(),
        cc.offset_z.get(),
    ];
    (v.iter().map(|f| f.to_bits()).collect(), *cam.borrow_mut().projection_matrix())
}

/// For every classic zoom and rotation, the orthographic parameters of the pose `set_camera_mode(Orthographic)` seeds (classic yaw sum, `kPitchViewAngle[zoom]`, stage zoom + 1, multiplier 1) must equal the classic camera's values to the bit.
/// Why: entering Orthographic must not move a pixel.
#[test]
fn classic_pose_rebuilds_the_classic_params_bit_for_bit() {
    for z in 0..5 {
        for r in 0..4 {
            let (cc, cam) = with_camera();
            cc.zoom.set(z);
            cc.rotation.set(r);
            cc.update_camera_zoom_and_rotation_params();
            let classic = snapshot(&cc, &cam);
            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            let pose = OrthoCameraPose {
                target: [0.0; 3],
                yaw: cc.classic_yaw_f32(r),
                pitch: crate::free_camera::classic_pitch(z),
                zoom_stage: Some((z + 1) as u8),
                zoom_mult: 1.0,
            };
            assert!(cc.ortho_camera.borrow_mut().set_pose(pose));
            assert_eq!(cc.ortho_pose(), pose, "the classic pose is inside every clamp");
            cc.meters_per_pixel.set(0.0);
            cc.update_ortho_zoom_and_rotation_params(&cc.ortho_pose());
            assert_eq!(snapshot(&cc, &cam), classic, "zoom {z} rotation {r}");
            assert_eq!(rotation_of_yaw(pose.yaw), r);
        }
    }
}

/// Behaviour: the smooth zoom scales the visible ground by the factor even when the multiplier
/// leaves its range and the stage steps; at the ends of the stages the multiplier is clamped.
/// Why: `SC4-ModernCamera`'s continuous zoom; the classic stages' scales are not powers of two
/// (`kViewportCellPixelWidth` 8, 16, 32, 73, 146), so the rescale uses their real ratio.
#[test]
fn smooth_zoom_is_continuous_across_stages() {
    let mut s = OrthoCameraState::new();
    assert!(s.set_pose(OrthoCameraPose { zoom_stage: Some(2), zoom_mult: 1.0, ..s.pose() }));
    let mut mpp = s.meters_per_pixel(0, 1.0);
    for _ in 0..12 {
        assert!(s.zoom_by(0.8, 0, 1.0));
        let now = s.meters_per_pixel(0, 1.0);
        let at_end = s.pose().zoom_stage == Some(5) && s.pose().zoom_mult == ORTHO_ZOOM_MULT_MAX;
        if !at_end {
            assert!((f64::from(now) / f64::from(mpp) - 0.8).abs() < 1e-5, "{now} vs {mpp}");
        }
        let m = s.pose().zoom_mult;
        assert!((ORTHO_ZOOM_MULT_MIN..=ORTHO_ZOOM_MULT_MAX).contains(&m));
        mpp = now;
    }
    assert_eq!(s.pose().zoom_stage, Some(5));
    for _ in 0..40 {
        assert!(s.zoom_by(1.5, 0, 1.0));
    }
    assert_eq!((s.pose().zoom_stage, s.pose().zoom_mult), (Some(1), ORTHO_ZOOM_MULT_MIN));
    assert!(!s.zoom_by(0.0, 0, 1.0) && !s.zoom_by(f32::NAN, 0, 1.0));
}

/// Behaviour: the pose clamps (pitch 15..85 degrees, yaw wrapped, stage 1..=5, target inside the
/// bounds), rejects NaN, and bounds with a minimum above the maximum are refused.
/// Why: host safety bounds of the port-only mode.
#[test]
fn pose_and_bounds_clamp() {
    let mut s = OrthoCameraState::new();
    assert!(s.set_target_bounds(Some([0.0, 0.0, 1024.0, 2048.0])));
    assert!(s.set_pose(OrthoCameraPose {
        target: [-5.0, 3.0, 9000.0],
        yaw: -0.5,
        pitch: 2.0,
        zoom_stage: Some(9),
        zoom_mult: 7.0,
    }));
    let p = s.pose();
    assert_eq!(p.target, [0.0, 3.0, 2048.0]);
    assert!((p.yaw - (std::f32::consts::TAU - 0.5)).abs() < 1e-6);
    assert_eq!((p.pitch, p.zoom_stage, p.zoom_mult), (ORTHO_PITCH_MAX, Some(5), ORTHO_ZOOM_MULT_MAX));
    assert!(s.orbit(0.0, -10.0));
    assert_eq!(s.pose().pitch, ORTHO_PITCH_MIN);
    assert!(!s.set_pose(OrthoCameraPose { yaw: f32::NAN, ..p }));
    assert!(!s.set_target_bounds(Some([10.0, 0.0, 5.0, 1.0])));
    assert!(s.set_target_bounds(None));
}

/// Behaviour: Classic -> Orthographic seeds the pose from the classic view; an orbit past 45
/// degrees moves the control's rotation to the nearest classic one and a stage change its zoom;
/// Orthographic -> Classic keeps them, and Orthographic <-> Free goes through Classic.
/// Why: the rest of the game (LOD, picking, the renderer's zoom tables) reads `zoom` and
/// `rotation`.
#[test]
fn mode_switches_keep_zoom_and_rotation_in_sync() {
    let cc = CameraControlImpl::new();
    cc.zoom.set(2);
    cc.rotation.set(1);
    cc.view_target_position.set([500.0, 0.0, 600.0]);
    assert!(cc.set_camera_mode(CameraMode::Orthographic));
    assert!(cc.ortho_camera_active() && !cc.free_camera_active());
    let p = cc.ortho_pose();
    assert_eq!((p.target, p.zoom_stage, p.zoom_mult), ([500.0, 0.0, 600.0], Some(3), 1.0));
    assert_eq!(p.yaw, cc.classic_yaw_f32(1));
    assert!(cc.ortho_orbit(std::f32::consts::FRAC_PI_2, 0.0));
    assert_eq!(cc.rotation.get(), 2);
    assert!(cc.set_ortho_pose(OrthoCameraPose { zoom_stage: Some(5), ..cc.ortho_pose() }));
    assert_eq!(cc.zoom.get(), 4);
    assert!(cc.set_ortho_target_bounds(Some([0.0, 0.0, 100.0, 100.0])));
    assert_eq!(cc.view_target_position.get(), [100.0, 0.0, 100.0]);
    assert!(!cc.set_camera_mode(CameraMode::Orthographic));
    assert!(cc.set_camera_mode(CameraMode::Free));
    assert!(cc.free_camera_active());
    assert_eq!(cc.free_camera_state().bucket(), (4, 2));
    assert!(cc.set_camera_mode(CameraMode::Orthographic));
    assert!(cc.ortho_camera_active());
    assert!(cc.set_camera_mode(CameraMode::Classic));
    assert_eq!(cc.camera_mode(), CameraMode::Classic);
    assert_eq!((cc.zoom.get(), cc.rotation.get()), (4, 2));
}

/// Behaviour: an orbit inside a classic quadrant (and a smooth zoom inside a stage) leaves the
/// control's zoom/rotation and the change records alone, so it stays a type-4 refresh; crossing a
/// facade normal (67.5 degrees past the rotation's classic yaw) plus the free camera's yaw deadzone commits the new rotation
/// (a type-2 change: `PostViewZoom` -> `DoViewRotationChange2`, other-facing models and a new quad
/// grid), and the way back needs the same deadzone.
/// Why: without hysteresis an orbit hovering at a quadrant edge swapped every model each frame;
/// without a commit the baked models kept facing the old rotation (back-face culled).
#[test]
fn orbit_commits_the_rotation_with_hysteresis() {
    let deg = |d: f32| d.to_radians();
    let cc = CameraControlImpl::new();
    cc.zoom.set(2);
    cc.rotation.set(1);
    assert!(cc.set_camera_mode(CameraMode::Orthographic));
    let records = || (cc.prev_rotation.get(), cc.new_rotation.get(), cc.prev_zoom.get(), cc.new_zoom.get());
    let before = records();
    assert!(cc.ortho_orbit(deg(30.0), deg(-5.0)));
    assert!(cc.ortho_zoom_by(0.9));
    assert_eq!((cc.zoom.get(), cc.rotation.get()), (2, 1), "inside the quadrant and the stage");
    assert_eq!(records(), before, "no change record: a smooth type-4 move");
    assert!(cc.ortho_orbit(deg(25.0), 0.0));
    assert_eq!(cc.rotation.get(), 1, "55 degrees past classic yaw 1: before the facade normal at 67.5");
    assert!(cc.ortho_orbit(deg(10.0), 0.0));
    assert_eq!(cc.rotation.get(), 1, "65 degrees: before the facade normal");
    assert!(cc.ortho_orbit(deg(3.0), 0.0));
    assert_eq!(cc.rotation.get(), 1, "68 degrees: inside the 4-degree deadzone");
    assert!(cc.ortho_orbit(deg(7.0), 0.0));
    assert_eq!(cc.rotation.get(), 2, "75 degrees: past 67.5 + 4");
    assert_eq!((cc.prev_rotation.get(), cc.new_rotation.get()), (1, 2), "the change is recorded");
    assert!(cc.ortho_orbit(deg(-4.0), 0.0));
    assert_eq!(cc.rotation.get(), 2, "71 degrees: back inside the deadzone, kept");
    assert!(cc.ortho_orbit(deg(-11.0), 0.0));
    assert_eq!(cc.rotation.get(), 1, "60 degrees: before the normal by more than the deadzone, back");
}

/// Behaviour: with the `endless_horizon` mod on and no city open (the region view's camera, whose city size is the
/// region's), the classic near and far planes are the original's formula at every zoom: with `d` the target
/// distance, `p` the zoom's pitch and `diag` the diagonal of the city size held to at least 4096 m per side,
/// `near = 0.95 * (d / cos p - diag / cos p)` and `far = 1.5 * d / cos p`. The orthographic mode seeded from the
/// classic pose keeps the same planes, and the free camera's far plane is its lens's.
/// Why: `UpdateCameraZoomAndRotationParams` derives the planes from the pitch and the city size only; planes widened
/// for a neighbour ring clipped and z-fought the region view.
#[test]
fn region_camera_planes_unchanged_by_horizon() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::test_support::horizon_on();
    assert!(crate::horizon_rules::active());
    let (w, d) = (8.0 * 1024.0f32, 6.0 * 1024.0f32);
    for z in 0..5 {
        let (cc, cam) = with_camera();
        cc.city_width.set(w);
        cc.city_depth.set(d);
        cc.zoom.set(z);
        cc.update_camera_zoom_and_rotation_params();
        let diag = (w * w + d * d).sqrt();
        let (_, c) = sincosf_x86(K_PITCH_VIEW_ANGLE[z.wrap::<usize>()]);
        let dist = cc.target_distance.get() / c;
        let near = (f64::from(dist - diag / c) * 0.95).to_f32_lossy();
        let far = 1.5f32 * dist;
        assert_eq!(cc.near_clip_distance.get().to_bits(), near.to_bits(), "near at zoom {z}");
        assert_eq!(cc.far_clip_distance.get().to_bits(), far.to_bits(), "far at zoom {z}");

        let classic = snapshot(&cc, &cam);
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        let pose = OrthoCameraPose {
            target: [0.0; 3],
            yaw: cc.classic_yaw_f32(0),
            pitch: crate::free_camera::classic_pitch(z),
            zoom_stage: Some((z + 1) as u8),
            zoom_mult: 1.0,
        };
        assert!(cc.ortho_camera.borrow_mut().set_pose(pose));
        cc.update_ortho_zoom_and_rotation_params(&cc.ortho_pose());
        assert_eq!(snapshot(&cc, &cam), classic, "orthographic planes at zoom {z}");
    }
    let free = crate::free_camera::FreeCameraState::new();
    assert_eq!(free.effective_far().to_bits(), free.lens().far.to_bits(), "the free camera's far plane is its lens's");
}
