//! Mac trackpad gestures on the city view: two-finger scroll pans, pinch zooms, and two-finger rotation turns the view.
//! On the region screen a two-finger scroll pans the region map the same way.
//! Trackpads cannot hold a mouse button while moving, so panning here comes from scroll gestures rather than right-button drag.
//! Mouse wheels and buttons are not handled in this module. av_win::winit_input sends a [`Gesture`] only for precise pixel scrolling, pinch, and rotation.
//! Every gesture acts only when the city view, or the region screen's map, is under the cursor and no modal dialog is up. Elsewhere (a panel, a list, a dialog) it falls back to av_win's fallback, where scrolling becomes wheel notches.
//! City gestures use the same camera scroll, zoom, rotate, and temporary sim pause that the arrow keys and right-button scroll use.

use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_render::free_camera::CameraMode;
use av_win::platform::Gesture;

use crate::camera_control::CameraControlImpl;
use crate::view3_d_win::View3DWin;
use av_ui::win_region_screen::{REGION_SCREEN_ID, WinRegionScreen};
use framework::cast::*;

/// Smooth zoom multiplier per pinch step in port-only Orthographic / Free camera modes (`< 1` zooms in).
const PORT_CAMERA_PINCH_FACTOR: f32 = 0.8;

/// Makes [`handle`] the game thread's gesture handler (avenue's main and the test kernel).
pub fn install() {
    av_win::platform::set_gesture_handler(Some(Rc::new(handle)));
}

/// Arguments for the camera's viewport-angle scroll that move the ground under the fingers by a (dx, dy) swipe. The camera moves the opposite way, (-dx, -dy), on screen.
/// The angle uses screen convention with y pointing down: 0 is east and pi/2 is south.
/// The scroll distance is `dist * speed` camera-plane units. Each screen point is `plane_per_point` units, which is meters per pixel multiplied by the view transform's scale.
/// Returns None for no movement or a degenerate camera.
pub fn swipe_scroll(dx: f64, dy: f64, plane_per_point: f32, speed: f32) -> Option<(f32, f32)> {
    let len = dx.hypot(dy);
    let per = f64::from(plane_per_point) / f64::from(speed);
    if len == 0.0 || !len.is_finite() || !per.is_finite() || per <= 0.0 {
        return None;
    }
    Some(((0.0 - dy).atan2(0.0 - dx).to_f32_lossy(), (len * per).to_f32_lossy()))
}

/// Moves a target in the horizontal `(x, z)` ground plane so the ground follows a `(dx, dy)`
/// screen-point swipe for a camera with `yaw`, `pitch` and horizontal `meters_per_point`.
fn pan_ground_target(
    target: [f32; 3],
    yaw: f32,
    pitch: f32,
    meters_per_point: f64,
    dx: f64,
    dy: f64,
) -> Option<[f32; 3]> {
    if !dx.is_finite() || !dy.is_finite() || !meters_per_point.is_finite() || meters_per_point <= 0.0 {
        return None;
    }
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    let sin_pitch = f64::from(pitch).sin().abs().max(0.15);
    let right = -dx * meters_per_point;
    let forward = dy * meters_per_point / sin_pitch;
    let (s, c) = f64::from(yaw).sin_cos();
    let nx = f64::from(target[0]) - forward * c + right * s;
    let nz = f64::from(target[2]) - forward * s - right * c;
    if !nx.is_finite() || !nz.is_finite() {
        return None;
    }
    Some([nx.to_f32_lossy(), target[1], nz.to_f32_lossy()])
}

/// Applies a trackpad scroll directly to `CameraControlImpl` in `Orthographic` or `Free` camera
/// modes (where the Classic `scroll_bounds_polygon` and `meters_per_pixel` do not match the free
/// pose). Returns `true` if handled (i.e. non-Classic mode), `false` if Classic should run.
pub fn pan_port_camera(cc: &CameraControlImpl, dx: f64, dy: f64) -> bool {
    match cc.camera_mode() {
        CameraMode::Classic => false,
        CameraMode::Orthographic => {
            let pose = cc.ortho_pose();
            let mpp = f64::from(cc.ortho_camera_state().meters_per_pixel(cc.zoom.get(), cc.custom_magnification.get()));
            if let Some(target) = pan_ground_target(pose.target, pose.yaw, pose.pitch, mpp, dx, dy) {
                cc.set_ortho_pose(av_render::free_camera::OrthoCameraPose { target, ..pose });
            }
            true
        }
        CameraMode::Free => {
            let state = cc.free_camera_state();
            let pose = state.pose();
            let vh = f64::from(cc.viewport_height.get().max(1));
            let fov_rad = f64::from(state.lens().fov_y_deg).to_radians();
            let mpp = 2.0 * f64::from(pose.distance) * (fov_rad * 0.5).tan() / vh;
            if let Some(target) = pan_ground_target(pose.target, pose.yaw, pose.pitch, mpp, dx, dy) {
                cc.set_free_pose(av_render::free_camera::FreeCameraPose { target, ..pose });
            }
            true
        }
    }
}

/// Applies a trackpad pinch zoom directly to `CameraControlImpl` in `Orthographic` or `Free` camera
/// modes (so pinching zooms smoothly without snapping back to a Classic bucket or resetting yaw).
/// Returns `true` if handled, `false` if Classic `view.zoom_in/out` should run.
pub fn zoom_port_camera(cc: &CameraControlImpl, steps: i32) -> bool {
    let clamped = steps.clamp(-4, 4);
    if clamped == 0 {
        return cc.camera_mode() != CameraMode::Classic;
    }
    match cc.camera_mode() {
        CameraMode::Classic => false,
        CameraMode::Orthographic => {
            cc.ortho_zoom_by(PORT_CAMERA_PINCH_FACTOR.powi(clamped));
            true
        }
        CameraMode::Free => {
            let pose = cc.free_pose();
            let distance = pose.distance * PORT_CAMERA_PINCH_FACTOR.powi(clamped);
            cc.set_free_pose(av_render::free_camera::FreeCameraPose { distance, ..pose });
            true
        }
    }
}

/// Applies a trackpad rotation directly to `CameraControlImpl` in `Orthographic` or `Free` camera
/// modes (preserving smooth pitch and zoom). Returns `true` if handled, `false` for Classic.
pub fn rotate_port_camera(cc: &CameraControlImpl, steps: i32) -> bool {
    let clamped = steps.clamp(-4, 4);
    if clamped == 0 {
        return cc.camera_mode() != CameraMode::Classic;
    }
    match cc.camera_mode() {
        CameraMode::Classic => false,
        CameraMode::Orthographic => {
            cc.ortho_orbit(clamped.to_f32_lossy() * FRAC_PI_2, 0.0);
            true
        }
        CameraMode::Free => {
            let pose = cc.free_pose();
            cc.set_free_pose(av_render::free_camera::FreeCameraPose {
                yaw: pose.yaw + clamped.to_f32_lossy() * FRAC_PI_2,
                ..pose
            });
            true
        }
    }
}

/// Takes a trackpad gesture over the city view or the region map (true); false leaves it to av_win's fallback.
pub fn handle(g: &Gesture) -> bool {
    city_gesture(g) || region_gesture(g)
}

/// Takes a trackpad gesture over the city view.
fn city_gesture(g: &Gesture) -> bool {
    let (x, y) = match *g {
        Gesture::Scroll { x, y, .. } | Gesture::Zoom { x, y, .. } | Gesture::Rotate { x, y, .. } => (x, y),
    };
    let Some(v) = ctx().try_view3d() else { return false };
    let Some(view) = View3DWin::concrete(&v) else { return false };
    let Some(vw) = ctx().try_view3d_win() else { return false };
    let Some(wm) = av_win::services::wm() else { return false };
    if wm.get_modal_win().is_some() {
        return false;
    }
    let Some(main) = wm.get_main_window() else { return false };
    match main.get_child_window_from_cursor_point(x, y) {
        Some(hit) if hit.win().handle() == vw.win().handle() => {}
        _ => return false,
    }
    let cc = view.camera.borrow().as_ref().and_then(CameraControlImpl::concrete);
    match *g {
        Gesture::Scroll { dx, dy, .. } => {
            if dx != 0.0 || dy != 0.0 {
                pan(&view, dx, dy);
            }
        }
        Gesture::Zoom { steps, .. } => {
            if cc.as_deref().is_some_and(|c| zoom_port_camera(c, steps)) {
                view.do_temporary_sim_hidden_pause();
            } else if steps > 0 {
                // Clamp Classic pinch to at most one zoom level per gesture event so a burst
                // of macOS pinch events never skips multiple zoom levels in one turn.
                view.zoom_in();
            } else if steps < 0 {
                view.zoom_out();
            }
        }
        // A counter-clockwise twist is RotateLeft (the `,` key's turn), clockwise RotateRight.
        Gesture::Rotate { steps, .. } => {
            if cc.as_deref().is_some_and(|c| rotate_port_camera(c, steps)) {
                view.do_temporary_sim_hidden_pause();
            } else if steps > 0 {
                view.rotate_left();
            } else if steps < 0 {
                view.rotate_right();
            }
        }
    }
    true
}

/// The region screen, while it is the game's screen.
fn region_screen() -> Option<Rc<WinRegionScreen>> {
    let screen = crate::sl::win_app()?.current_screen.borrow().clone()?;
    if screen.get_id() != REGION_SCREEN_ID {
        return None;
    }
    WinRegionScreen::concrete(&screen)
}

/// Takes a two-finger scroll over the region screen's map: the map follows the fingers and stays inside the region's
/// limits ([`WinRegionScreen::pan_by_swipe`]). A swipe over a panel, the HTML HUD or a dialog is left to them, and so
/// are pinch and rotation, which the region map has no use for.
fn region_gesture(g: &Gesture) -> bool {
    let Gesture::Scroll { x, y, dx, dy, .. } = *g else { return false };
    let Some(screen) = region_screen() else { return false };
    let Some(wm) = av_win::services::wm() else { return false };
    if wm.get_modal_win().is_some() {
        return false;
    }
    let Some(main) = wm.get_main_window() else { return false };
    if !screen.takes_map_gesture(main.get_child_window_from_cursor_point(x, y).as_ref()) {
        return false;
    }
    screen.pan_by_swipe(dx, dy);
    true
}

/// Moves the camera so the ground follows a (dx, dy) point swipe, by the camera's own scroll
/// (the arrow keys' and the right-button scroll's `ScrollByViewportAngle`): the move is on the
/// camera plane, held by the scroll bounds (`ClampScrollToBounds`, sliding along an edge), and
/// drops back to the terrain (or the ground plane over the void). The measure is analytic, from
/// the zoom's meters per pixel: no terrain pick, so it works with the whole view over the void
/// past the map's edge, where picking the terrain under the view found nothing and the pan
/// stopped for good.
fn pan(view: &View3DWin, dx: f64, dy: f64) {
    let Some(cam) = view.camera.borrow().clone() else { return };
    let Some(cc) = CameraControlImpl::concrete(&cam) else { return };
    let before = cc.view_target_position.get();
    if pan_port_camera(&cc, dx, dy) {
        if cc.view_target_position.get() != before {
            view.do_temporary_sim_hidden_pause();
        }
        return;
    }
    let Some(camera) = cc.camera.borrow().clone() else { return };
    let zoom_idx = cc.zoom.get().clamp(0, 4).wrap::<usize>();
    let speed = cc.scroll_speed.get()[zoom_idx];
    let raw_scale = camera.view_xform().1;
    let xform_scale = if raw_scale.is_finite() && raw_scale > 0.0 { raw_scale } else { 1.0 };
    let plane_per_point = cc.meters_per_pixel.get() * xform_scale;
    let Some((angle, dist)) = swipe_scroll(dx, dy, plane_per_point, speed) else { return };
    // ScrollByViewportAngle takes SL::TerrainView without a null test (the original's crash).
    if av_lib::sl_accessor::terrain_view().is_none() {
        return;
    }
    cc.scroll_by_viewport_angle(angle, dist);
    if cc.view_target_position.get() != before {
        view.do_temporary_sim_hidden_pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_control::{ControlCamera, intersect_with_ground_plane};
    use av_iface::{Vector2, Vector3};

    /// An orthographic camera looking down 30 degrees, its yaw the camera control's -pi/8 plus a quarter turn per view
    /// rotation: only the view transform, what the plane conversions read.
    struct Cam([f32; 9]);
    impl ControlCamera for Cam {
        fn view_xform(&self) -> ([f32; 9], f32) {
            (self.0, 1.0)
        }
        fn set_viewport(&self, _: f32, _: f32) {}
        fn set_ortho(&self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn set_position(&self, _: &[f32; 3]) {}
        fn look_at(&self, _: &[f32; 3], _: &[f32; 3]) {}
        fn set_viewport_offset(&self, _: &[f32; 2]) {}
        fn project(&self, _: &[f32; 3], _: &mut [f32; 3]) {}
    }

    const MAP: f32 = 1024.0;
    /// Side margin of the scroll bounds, applied on every side: the view centre may go 500 m past the map edge.
    const MARGIN: f32 = 500.0;
    /// Meters per point at zooms 1..5 (the closest zoom shows ~50 m across an 800 point view).
    const MPP: [f32; 5] = [8.0, 4.0, 1.0, 0.25, 0.0625];

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    fn norm(a: [f32; 3]) -> [f32; 3] {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        a.map(|v| v / l)
    }

    /// The real camera control at view rotation `rot`, zoom `zoom`, looking at `target` (on the
    /// ground plane), its scroll bounds the map square grown by [`MARGIN`] on the camera plane.
    fn camera(rot: i32, zoom: usize, target: [f32; 2]) -> Rc<CameraControlImpl> {
        let cc = CameraControlImpl::new();
        let yaw = -std::f32::consts::FRAC_PI_8 + std::f32::consts::FRAC_PI_2 * (1 + rot).to_f32_lossy();
        let pitch = 0.5235988f32;
        let f = norm([-pitch.cos() * yaw.cos(), -pitch.sin(), -pitch.cos() * yaw.sin()]);
        let r = norm(cross(f, [0.0, 1.0, 0.0]));
        let u = cross(r, f);
        *cc.camera.borrow_mut() = Some(Rc::new(Cam([r[0], r[1], r[2], u[0], u[1], u[2], -f[0], -f[1], -f[2]])));
        cc.view_direction.set(f);
        cc.target.set([MAP / 2.0 - f[0] * 8192.0, -f[1] * 8192.0, MAP / 2.0 - f[2] * 8192.0]);
        cc.zoom.set(zoom.cast_signed().trunc());
        cc.meters_per_pixel.set(MPP[zoom]);
        cc.view_target_position.set([target[0], 0.0, target[1]]);
        let corners =
            [[-MARGIN, -MARGIN], [MAP + MARGIN, -MARGIN], [MAP + MARGIN, MAP + MARGIN], [-MARGIN, MAP + MARGIN]];
        let mut poly: Vec<Vector2> = corners.iter().map(|c| plane(&cc, [c[0], 0.0, c[1]])).collect();
        // The edges' normals in ClampScrollToBounds want the polygon counter-clockwise on the plane.
        if area(&poly) < 0.0 {
            poly.reverse();
        }
        *cc.scroll_bounds_polygon.borrow_mut() = poly;
        cc
    }

    fn area(p: &[Vector2]) -> f32 {
        (0..p.len()).map(|i| p[i].x * p[(i + 1) % p.len()].y - p[(i + 1) % p.len()].x * p[i].y).sum()
    }

    fn plane(cc: &CameraControlImpl, w: [f32; 3]) -> Vector2 {
        let mut p = Vector2 { x: 0.0, y: 0.0 };
        cc.convert_world_point_to_camera_plane_point(&Vector3 { x: w[0], y: w[1], z: w[2] }, &mut p);
        p
    }

    /// Plane part of the viewport-angle scroll. The map is flat at y = 0, so dropping to the terrain is the same as dropping to the ground plane.
    /// x advances by cos(angle) and y decreases by sin(angle). The position is then clamped to the scroll bounds and converted back to world space.
    fn scroll(cc: &CameraControlImpl, angle: f32, dist: f32) {
        let scroll_dist = dist * cc.scroll_speed.get()[cc.zoom.get().wrap::<usize>()];
        let t = cc.view_target_position.get();
        let from = plane(cc, t);
        let to = Vector2 { x: from.x + angle.cos() * scroll_dist, y: from.y - angle.sin() * scroll_dist };
        let mut out = Vector2 { x: 0.0, y: 0.0 };
        cc.clamp_scroll_to_bounds(&from, &to, &mut out);
        let mut w = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        cc.convert_camera_plane_point_to_world_point(&out, &mut w);
        let f = cc.view_direction.get();
        let mut hit = w;
        intersect_with_ground_plane(&w, &Vector3 { x: f[0], y: f[1], z: f[2] }, &mut hit);
        cc.view_target_position.set([hit.x, hit.y, hit.z]);
    }

    /// `pan` on the camera control alone (the same measure, then the game's scroll).
    fn swipe(cc: &CameraControlImpl, dx: f64, dy: f64) {
        let speed = cc.scroll_speed.get()[cc.zoom.get().wrap::<usize>()];
        if let Some((a, d)) = swipe_scroll(dx, dy, cc.meters_per_pixel.get(), speed) {
            scroll(cc, a, d);
        }
    }

    /// Where the world point `w` is on screen, in points from the view's centre (y down).
    fn screen(cc: &CameraControlImpl, w: [f32; 3]) -> [f32; 2] {
        let (p, c) = (plane(cc, w), plane(cc, cc.view_target_position.get()));
        let m = cc.meters_per_pixel.get();
        [(p.x - c.x) / m, -(p.y - c.y) / m]
    }

    fn close(a: [f32; 2], b: [f32; 2], eps: f32) -> bool {
        (a[0] - b[0]).abs() <= eps && (a[1] - b[1]).abs() <= eps
    }

    fn inside(cc: &CameraControlImpl) -> bool {
        let p = plane(cc, cc.view_target_position.get());
        let poly = cc.scroll_bounds_polygon.borrow();
        let tol = 1e-3 * (1.0 + area(&poly).abs().sqrt());
        (0..poly.len()).all(|i| {
            let (a, b) = (&poly[i], &poly[(i + 1) % poly.len()]);
            let e = ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)) / (b.x - a.x).hypot(b.y - a.y);
            e >= -tol
        })
    }

    /// Behaviour: the scroll goes against the fingers in the original's screen angles (the
    /// right-button scroll's 0 = east, pi/2 = south, ViewInputControlCityScroll): a swipe
    /// to the left scrolls east, a swipe up scrolls south, a swipe down north; the distance is
    /// the swipe in plane units over the zoom's scroll speed. No movement, no scroll.
    #[test]
    fn swipe_scroll_uses_the_original_scroll_angles() {
        assert_eq!(swipe_scroll(-10.0, 0.0, 2.0, 4.0), Some((0.0, 5.0)));
        assert_eq!(swipe_scroll(0.0, -10.0, 2.0, 4.0), Some((std::f32::consts::FRAC_PI_2, 5.0)));
        assert_eq!(swipe_scroll(0.0, 10.0, 2.0, 4.0), Some((-std::f32::consts::FRAC_PI_2, 5.0)));
        assert_eq!(swipe_scroll(10.0, 0.0, 2.0, 4.0), Some((std::f32::consts::PI, 5.0)));
        assert_eq!(swipe_scroll(0.0, 0.0, 2.0, 4.0), None);
        assert_eq!(swipe_scroll(1.0, 0.0, 2.0, 0.0), None);
        assert_eq!(swipe_scroll(f64::NAN, 0.0, 2.0, 4.0), None);
    }

    /// Behaviour: away from the bounds, the ground point under the fingers stays under them,
    /// at all 4 view rotations and all 5 zooms.
    #[test]
    fn the_ground_follows_the_fingers_at_every_rotation_and_zoom() {
        for rot in 0..4 {
            for zoom in 0..5 {
                let cc = camera(rot, zoom, [MAP / 2.0, MAP / 2.0]);
                let probe = [MAP / 2.0 + 3.0, 0.0, MAP / 2.0 - 2.0];
                let before = screen(&cc, probe);
                swipe(&cc, 17.0, -9.0);
                let after = screen(&cc, probe);
                assert!(
                    close(after, [before[0] + 17.0, before[1] - 9.0], 0.05),
                    "rot {rot} zoom {zoom}: {before:?} -> {after:?}"
                );
            }
        }
    }

    /// Behaviour (owner's report, "the trackpad pan stops at the map's edge"): at the closest
    /// zoom the bounds let the view centre 500 m past the map, so the whole view shows the void
    /// and no terrain pick hits. The pan needs no pick: it keeps following the fingers there
    /// and the swipe back returns at once.
    #[test]
    fn pans_with_the_whole_view_over_the_void() {
        for rot in 0..4 {
            let cc = camera(rot, 4, [MAP + 400.0, MAP + 400.0]);
            let t0 = cc.view_target_position.get();
            let probe = [t0[0] + 1.0, 0.0, t0[2] + 1.0];
            let before = screen(&cc, probe);
            swipe(&cc, 40.0, 25.0);
            assert!(close(screen(&cc, probe), [before[0] + 40.0, before[1] + 25.0], 0.05), "rot {rot}");
            swipe(&cc, -40.0, -25.0);
            let t1 = cc.view_target_position.get();
            assert!((t1[0] - t0[0]).abs() < 0.01 && (t1[2] - t0[2]).abs() < 0.01, "rot {rot}: {t0:?} -> {t1:?}");
        }
    }

    /// Behaviour: pushing into every edge and corner, at all 4 rotations, holds the view
    /// inside the scroll bounds, and the swipe back moves at once by the whole swipe.
    #[test]
    fn pans_into_every_edge_and_corner_and_back() {
        for rot in 0..4 {
            for (dx, dy) in
                [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            {
                let cc = camera(rot, 0, [MAP / 2.0, MAP / 2.0]);
                for _ in 0..200 {
                    swipe(&cc, dx * 40.0, dy * 40.0);
                    assert!(inside(&cc), "rot {rot} ({dx}, {dy}) left the bounds");
                }
                let stuck = cc.view_target_position.get();
                swipe(&cc, dx * 40.0, dy * 40.0);
                assert_eq!(cc.view_target_position.get(), stuck, "rot {rot} ({dx}, {dy}) never reached the bounds");
                let probe = [stuck[0], 0.0, stuck[2]];
                let before = screen(&cc, probe);
                swipe(&cc, -dx * 4.0, -dy * 4.0);
                let after = screen(&cc, probe);
                assert!(
                    close(after, [before[0] - dx.to_f32_lossy() * 4.0, before[1] - dy.to_f32_lossy() * 4.0], 0.05),
                    "rot {rot} ({dx}, {dy}) back: {before:?} -> {after:?}"
                );
            }
        }
    }

    /// Behaviour: a diagonal swipe against an edge slides along it (`ClampScrollToBounds`
    /// projects the rest of the move onto the edge) instead of stopping, on every edge at every
    /// rotation. The camera goes against the swipe, (-dx, +dy) on the plane (y up).
    #[test]
    fn a_diagonal_swipe_slides_along_the_edge() {
        for rot in 0..4 {
            let edges = camera(rot, 0, [0.0, 0.0]).scroll_bounds_polygon.borrow().len();
            for e in 0..edges {
                let cc = camera(rot, 0, [0.0, 0.0]);
                let (a, b) = {
                    let poly = cc.scroll_bounds_polygon.borrow();
                    (poly[e], poly[(e + 1) % edges])
                };
                let len = (b.x - a.x).hypot(b.y - a.y);
                let (tx, ty) = ((b.x - a.x) / len, (b.y - a.y) / len);
                let (nx, ny) = (ty, -tx); // outward on a counter-clockwise polygon
                // Start 50 m inside the edge's middle.
                let start = Vector2 { x: (a.x + b.x) / 2.0 - nx * 50.0, y: (a.y + b.y) / 2.0 - ny * 50.0 };
                let mut w = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                cc.convert_camera_plane_point_to_world_point(&start, &mut w);
                cc.view_target_position.set([w.x, w.y, w.z]);
                let push = |cx: f32, cy: f32| swipe(&cc, f64::from(-cx * 40.0), f64::from(cy * 40.0));
                for _ in 0..20 {
                    push(nx, ny);
                }
                let held = cc.view_target_position.get();
                push(nx, ny);
                assert_eq!(cc.view_target_position.get(), held, "rot {rot} edge {e}: not held");
                push(nx + tx, ny + ty);
                let slid = plane(&cc, cc.view_target_position.get());
                let h = plane(&cc, held);
                let along = (slid.x - h.x) * tx + (slid.y - h.y) * ty;
                assert!(along > 20.0, "rot {rot} edge {e}: stuck on the edge ({along})");
                assert!(inside(&cc), "rot {rot} edge {e}: slid out of the bounds");
            }
        }
    }

    /// Behaviour: in `CameraMode::Orthographic`, trackpad pan moves the target in the yaw plane
    /// without snapping to Classic scroll bounds, pinch zooms smoothly (preserving yaw/pitch),
    /// and two-finger rotate orbits yaw while keeping pitch and `zoom_mult` intact.
    #[test]
    fn port_ortho_camera_pan_zoom_and_rotate_work_together() {
        let cc = CameraControlImpl::new();
        cc.zoom.set(2);
        cc.view_target_position.set([MAP / 2.0, 0.0, MAP / 2.0]);
        assert!(cc.set_camera_mode(CameraMode::Orthographic));
        let start = cc.ortho_pose();
        assert!(pan_port_camera(&cc, 40.0, -25.0));
        let after_pan = cc.ortho_pose();
        assert_ne!(after_pan.target, start.target, "ortho pan must move target");
        let before_zoom = cc.ortho_pose();
        assert!(zoom_port_camera(&cc, 1));
        let after_zoom = cc.ortho_pose();
        assert!(after_zoom.zoom_mult > before_zoom.zoom_mult, "pinch in must magnify");
        assert!((after_zoom.yaw - before_zoom.yaw).abs() < 1e-5, "pinch must preserve yaw");
        assert!((after_zoom.pitch - before_zoom.pitch).abs() < 1e-5, "pinch must preserve pitch");
        assert!(rotate_port_camera(&cc, 1));
        let after_rot = cc.ortho_pose();
        assert!((after_rot.pitch - after_zoom.pitch).abs() < 1e-5, "rotate must preserve pitch");
        assert!((after_rot.zoom_mult - after_zoom.zoom_mult).abs() < 1e-5, "rotate must preserve zoom_mult");
        // Panning again after zooming still moves cleanly.
        assert!(pan_port_camera(&cc, -20.0, 15.0));
        assert_ne!(cc.ortho_pose().target, after_rot.target, "pan after zoom+rotate must work");
    }

    /// Behaviour: in `CameraMode::Free`, trackpad pan scales with perspective distance/FOV, pinch
    /// adjusts distance smoothly (never snapping to a Classic bucket), and rotate orbits yaw.
    #[test]
    fn port_free_camera_pan_zoom_and_rotate_preserve_smooth_pose() {
        let cc = CameraControlImpl::new();
        cc.zoom.set(2);
        cc.view_target_position.set([MAP / 2.0, 0.0, MAP / 2.0]);
        assert!(cc.set_camera_mode(CameraMode::Free));
        let start = cc.free_pose();
        assert!(zoom_port_camera(&cc, 1));
        let zoomed = cc.free_pose();
        assert!(zoomed.distance < start.distance, "pinch in must move Free camera closer");
        assert!((zoomed.yaw - start.yaw).abs() < 1e-5, "pinch must preserve yaw");
        assert!((zoomed.pitch - start.pitch).abs() < 1e-5, "pinch must preserve pitch");
        assert!(pan_port_camera(&cc, 30.0, 20.0));
        assert_ne!(cc.free_pose().target, zoomed.target, "Free pan after zoom must move target");
        let before_rot = cc.free_pose();
        assert!(rotate_port_camera(&cc, -1));
        let after_rot = cc.free_pose();
        assert!((after_rot.distance - before_rot.distance).abs() < 1e-4, "rotate must preserve distance");
        assert!((after_rot.pitch - before_rot.pitch).abs() < 1e-5, "rotate must preserve pitch");
    }

    /// Behaviour: at Classic zoom 6 (`zoom = 4`, `custom_magnification = 2.0`), `meters_per_pixel`
    /// is halved and trackpad pan still tracks the fingers 1:1.
    #[test]
    fn classic_zoom_6_custom_magnification_pans_accurately() {
        let cc = camera(0, 4, [MAP / 2.0, MAP / 2.0]);
        cc.custom_magnification.set(2.0);
        cc.meters_per_pixel.set(MPP[4] / 2.0);
        let probe = [MAP / 2.0 + 1.0, 0.0, MAP / 2.0 - 1.0];
        let before = screen(&cc, probe);
        swipe(&cc, 24.0, -14.0);
        let after = screen(&cc, probe);
        assert!(close(after, [before[0] + 24.0, before[1] - 14.0], 0.05), "zoom 6 pan drift: {before:?} -> {after:?}");
    }

    /// The region screen as the game's screen, filling a test window manager's 800x600 main window, with base limits
    /// of +-1000 and a 200x100 panel in its top-left corner. The screen's own Init (the region's art and renderer)
    /// is marked done, so adding it as a child skips it.
    struct RegionRig {
        wm: Rc<av_win::mgr::WindowManager>,
        screen: Rc<WinRegionScreen>,
        _win: Rc<crate::win_app::WinApp>,
    }

    impl RegionRig {
        fn new() -> RegionRig {
            use av_win::flags::{ENABLED, IGNORE_MOUSE, INITIALIZED, VISIBLE};
            let (wm, _gs) = av_win::testing::setup(800, 600);
            let app = crate::app::Application::new("SimCity 4");
            let win = crate::win_app::WinApp::new(&app);
            drop(app);
            let screen = WinRegionScreen::new();
            let me: av_win::WinRef = screen.clone();
            me.set_id(REGION_SCREEN_ID);
            me.set_window_manager(Some(&wm));
            wm.add_window_to_valid_list(&me);
            // Mouse input on, as the screen's paint countdown leaves it once the screen is up.
            me.win().set_flags_raw((me.win().flags() | INITIALIZED | VISIBLE | ENABLED) & !IGNORE_MOUSE);
            let main = wm.get_main_window().expect("main window");
            assert!(main.child_add(&me));
            me.set_area(0, 0, 800, 600);
            let panel: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
            panel.set_window_manager(Some(&wm));
            wm.add_window_to_valid_list(&panel);
            assert!(me.child_add(&panel));
            panel.set_area(0, 0, 200, 100);
            panel.win().set_flags_raw(panel.win().flags() | VISIBLE | ENABLED);
            screen.put_base_limits([-1000, -1000, 1000, 1000]);
            screen.put_view_pos([0.0, 0.0]);
            win.current_screen.replace(Some(me));
            crate::sl::update(|g| g.win_app = Some(win.clone()));
            RegionRig { wm, screen, _win: win }
        }
    }

    impl Drop for RegionRig {
        fn drop(&mut self) {
            crate::sl::update(|g| g.win_app = None);
            ctx().clear_services();
            av_win::services::clear_all();
        }
    }

    fn swipe_at(x: i32, y: i32, dx: f64, dy: f64) -> Gesture {
        Gesture::Scroll { x, y, key_flags: 0, dx, dy, phase: av_win::platform::GesturePhase::Moved }
    }

    /// A two-finger swipe over the region map pans it with the fingers (natural direction: the map under the fingers
    /// moves by the swipe, so the view position moves the other way) and stays inside the region's limits. Before,
    /// the handler took gestures only over the city view, so on the region screen a swipe fell back to wheel notches,
    /// which the map ignores: the trackpad could not move the region at all.
    #[test]
    fn a_swipe_over_the_region_map_pans_it_inside_its_limits() {
        let rig = RegionRig::new();
        assert_eq!(
            rig.wm.get_main_window().and_then(|m| m.get_child_window_from_cursor_point(400, 300)).map(|w| w.get_id()),
            Some(REGION_SCREEN_ID)
        );
        assert!(handle(&swipe_at(400, 300, 30.0, -12.0)));
        assert_eq!(rig.screen.view_pos(), [-30.0, 12.0]);
        assert!(handle(&swipe_at(400, 300, -5000.0, 5000.0)));
        assert_eq!(rig.screen.view_pos(), [1000.0, -1000.0]);
    }

    /// A swipe over a panel is the panel's (it falls back to wheel notches there), and pinch and rotation over the map
    /// are not taken: the region map has no zoom or rotation.
    #[test]
    fn the_region_map_leaves_panels_pinch_and_rotation_alone() {
        let rig = RegionRig::new();
        assert!(!handle(&swipe_at(50, 50, 30.0, -12.0)));
        assert!(!handle(&Gesture::Zoom { x: 400, y: 300, steps: 1 }));
        assert!(!handle(&Gesture::Rotate { x: 400, y: 300, steps: 1 }));
        assert_eq!(rig.screen.view_pos(), [0.0, 0.0]);
    }

    /// Only the region screen's map pans: another screen (the city's, the boot screens) gets nothing from this path.
    #[test]
    fn a_swipe_on_another_screen_does_not_reach_the_region() {
        let rig = RegionRig::new();
        let me: av_win::WinRef = rig.screen.clone();
        me.set_id(0x1234_5678);
        assert!(!handle(&swipe_at(400, 300, 30.0, -12.0)));
        assert_eq!(rig.screen.view_pos(), [0.0, 0.0]);
    }
}
