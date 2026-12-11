//! `Render3D::port_frame_matrices` supplies what the host's shader frame block reads. The values must come from the camera's own projection and view matrices, the fog passed to the fog setter during the translated view update, and the lighting manager's sun direction.
use super::*;

fn mat(r: &[[f32; 4]; 4]) -> [f32; 16] {
    let mut m = [0.0; 16];
    for i in 0..4 {
        m[4 * i..4 * i + 4].copy_from_slice(&r[i]);
    }
    m
}

/// Behaviour: without a camera the matrices are identities and the eye the origin; the fog comes
/// from the fog fields. Without a camera control the mode is Classic.
#[test]
fn defaults_without_a_camera() {
    let r = Render3D::new();
    r.st.borrow_mut().fog_color = [0.1, 0.2, 0.3, 1.0];
    r.st.borrow_mut().fog_range = [100.0, 900.0];
    let f = r.port_frame_matrices();
    assert_eq!(mat(&f.view), IDENTITY16);
    assert_eq!(mat(&f.proj), IDENTITY16);
    assert_eq!(f.camera_pos, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(f.fog_color, [0.1, 0.2, 0.3, 1.0]);
    assert_eq!(f.fog_range, [100.0, 900.0, 0.0, 0.0]);
    assert_eq!(r.port_camera_mode(), CameraMode::Classic);
}

/// Behaviour: with an orthographic camera looking at a target, `proj` is the camera's projection,
/// `view` maps the eye to the origin and the target onto -z, `inv_view_proj` inverts their
/// product, and `camera_pos` is the eye.
#[test]
fn matrices_come_from_the_camera() {
    let r = Render3D::new();
    let mut cam = ::av_scene3d::camera::Camera::new();
    cam.init();
    cam.set_viewport(1280.0, 720.0);
    cam.set_ortho(-640.0, 640.0, -360.0, 360.0, 10.0, 9000.0);
    cam.set_position([1000.0, 800.0, 1200.0]);
    cam.look_at([1500.0, 0.0, 1500.0], [0.0, 1.0, 0.0]);
    let proj = *cam.projection_matrix();
    let rc = Rc::new(RefCell::new(cam));
    *r.camera.borrow_mut() = Some(camera_from_any(&rc));
    let f = r.port_frame_matrices();
    assert_eq!(mat(&f.proj), proj);
    assert_eq!(f.camera_pos, [1000.0, 800.0, 1200.0, 1.0]);
    let v = mat(&f.view);
    let apply =
        |p: [f32; 3]| [0, 1, 2].map(|i| v[4 * i] * p[0] + v[4 * i + 1] * p[1] + v[4 * i + 2] * p[2] + v[4 * i + 3]);
    let eye = apply([1000.0, 800.0, 1200.0]);
    assert!(eye.iter().all(|c| c.abs() < 1e-2), "{eye:?}");
    let t = apply([1500.0, 0.0, 1500.0]);
    assert!(t[0].abs() < 1e-2 && t[1].abs() < 1e-2 && t[2] < 0.0, "{t:?}");
    let vp = port_mul4(&proj, &v);
    let id = port_mul4(&mat(&f.inv_view_proj), &vp);
    for (i, x) in id.iter().enumerate() {
        let want = if i % 5 == 0 { 1.0 } else { 0.0 };
        assert!((x - want).abs() < 1e-3, "{i}: {x}");
    }
}
