//! The classic camera over a city larger than the original's largest (4096 m a side): wherever the view target
//! scrolls, the camera stands in front of the city and looks down at it; up to 4096 m a side every number of the
//! camera is the original's.
use super::*;

/// A camera of `width` x `depth` metres: an open city's view's (`open_city`) or the region view's.
fn with_camera(
    width: f32,
    depth: f32,
    open_city: bool,
) -> (Rc<CameraControlImpl>, Rc<RefCell<::av_scene3d::camera::Camera>>) {
    let cc = CameraControlImpl::new();
    let cam = Rc::new(RefCell::new(::av_scene3d::camera::Camera::new()));
    cam.borrow_mut().set_viewport(1280.0, 720.0);
    *cc.camera.borrow_mut() = Some(cam.clone() as Rc<dyn ControlCamera>);
    cc.viewport_width.set(1280);
    cc.viewport_height.set(720);
    if open_city {
        cc.set_open_city_size(width, depth);
    } else {
        cc.set_city_size(width, depth);
    }
    cc.target_distance.set(8192.0);
    (cc, cam)
}

/// The original's clip planes for a `width` x `depth` city at the camera's pitch: `0.95 * (d - diag) / cos p` and
/// `1.5 * d / cos p`, with `d` the target distance and `diag` the diagonal of the size held to at least 4096 m a side.
fn original_planes(cc: &CameraControlImpl, width: f32, depth: f32) -> (f32, f32) {
    let (_, c7) = sincosf_x86(cc.pitch.get());
    let (wc, dc) = (width.max(4096.0), depth.max(4096.0));
    let diag = (wc * wc + dc * dc).sqrt();
    let dist_scaled = 8192.0f32 / c7;
    ((f64::from(dist_scaled - diag / c7) * 0.95).to_f32_lossy(), 1.5f32 * dist_scaled)
}

/// The original's eye and plane anchor for view target `t`: the target's projection onto the plane `offset` from the
/// rotation's base corner, and the base corner plus `offset`.
fn original_eye_and_anchor(cc: &CameraControlImpl, t: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut base = [0f32; 3];
    cc.get_base_target_position_for_rotation(&mut base, cc.rotation.get());
    let [bx, by, bz] = base;
    let (ox, o0, o1) = (cc.offset_x.get(), cc.offset_y.get(), cc.offset_z.get());
    let [vx, vy, vz] = t;
    let len_sq = o1 * o1 + (ox * ox + o0 * o0);
    let t_proj = 1.0f32 - ((vx - bx) * ox + (vy - by) * o0 + (vz - bz) * o1) / len_sq;
    ([vx + ox * t_proj, vy + o0 * t_proj, vz + t_proj * o1], [bx + ox, by + o0, o1 + bz])
}

fn bits(v: [f32; 3]) -> [u32; 3] {
    v.map(f32::to_bits)
}

/// The depth of `p` in front of the camera along its view direction.
fn depth(cc: &CameraControlImpl, p: [f32; 3]) -> f32 {
    let (eye, fwd) = (cc.camera_position.get(), cc.view_direction.get());
    (0..3).map(|i| (p[i] - eye[i]) * fwd[i]).sum()
}

/// The view targets of a `width` x `depth` city: its corners, its middle and the middles of its edges, on the
/// ground and 300 m up.
fn targets(width: f32, depth: f32) -> Vec<[f32; 3]> {
    let xs = [0.0, width / 2.0, width];
    let zs = [0.0, depth / 2.0, depth];
    let mut out = Vec::new();
    for y in [0.0, 300.0] {
        for x in xs {
            for z in zs {
                out.push([x, y, z]);
            }
        }
    }
    out
}

/// Behaviour: on the camera of an open 1024 x 1024-cell city (16384 m a side), and of 640 x 384 and 384 x 640-cell
/// ones, at every zoom and rotation and with the view target at each corner, the middle and the middle of each edge
/// (on the ground and 300 m up), the camera looks the classic way (away from its offset, down at the city), its eye
/// stands above the target, and the target lies in front of it between the near and far planes.
/// Why: the original puts the camera plane a fixed `target_distance / cos(pitch)` from the rotation's base corner
/// and looks from the target's projection on it at the target; up to its largest city (4096 m a side) every target
/// is well in front of that plane. The far half of a giant city lies past it: the camera turned around to face the
/// target, looking up from under the ground, so the far corner's view drew nothing and the screen kept the previous
/// frame (the whole-region giant city's far corner showed the centre's view to the pixel).
#[test]
fn large_city_targets_stay_in_front_of_the_camera() {
    for (w, d) in [(16384.0f32, 16384.0f32), (10240.0, 6144.0), (6144.0, 10240.0)] {
        for z in 0..5 {
            for r in 0..4 {
                let (cc, _cam) = with_camera(w, d, true);
                cc.zoom.set(z);
                cc.rotation.set(r);
                cc.update_camera_zoom_and_rotation_params();
                let (near, far) = (cc.near_clip_distance.get(), cc.far_clip_distance.get());
                let o = [cc.offset_x.get(), cc.offset_y.get(), cc.offset_z.get()];
                let len = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
                let classic = o.map(|v| -v / len);
                for t in targets(w, d) {
                    cc.view_target_position.set(t);
                    cc.update_camera_position_params();
                    let at = format!("{w} x {d} city, zoom {z}, rotation {r}, target {t:?}");
                    let fwd = cc.view_direction.get();
                    let along: f32 = (0..3).map(|i| fwd[i] * classic[i]).sum();
                    assert!(along > 0.9999, "{at}: the camera looks along {fwd:?}, not {classic:?}");
                    let eye = cc.camera_position.get();
                    assert!(eye[1] > t[1], "{at}: the eye {eye:?} is not above the target");
                    let dt = depth(&cc, t);
                    assert!(dt > 0.0 && dt > near && dt < far, "{at}: target depth {dt} outside {near}..{far}");
                    // The eye and the plane only moved back along the view axis: the view is the original's.
                    let (eye0, anchor0) = original_eye_and_anchor(&cc, t);
                    for (moved, was) in [(eye, eye0), (cc.target.get(), anchor0)] {
                        let side: [f32; 3] = std::array::from_fn(|i| moved[i] - was[i]);
                        let back: f32 = (0..3).map(|i| side[i] * -classic[i]).sum();
                        let off: f32 = (0..3).map(|i| (side[i] + classic[i] * back).powi(2)).sum::<f32>().sqrt();
                        assert!(back > 0.0 && off < 0.05, "{at}: moved by {side:?}, not straight back");
                    }
                }
            }
        }
    }
}

/// Behaviour: on the camera of an open city up to the original's largest (4096 m a side, any shape), at every zoom
/// and rotation and wherever the target scrolls, the clip planes are the original's
/// (`0.95 * (target_distance - diagonal) / cos(pitch)` and `1.5 * target_distance / cos(pitch)`), and the eye and the
/// plane's anchor are the original's projection of the target onto the plane `target_distance / cos(pitch)` from
/// the base corner, all to the bit.
/// Why: the giant-city clearance must never move an original city's camera; every saved view, thumbnail and
/// deterministic run reads these numbers.
#[test]
fn original_sizes_keep_the_original_camera() {
    for (w, d) in [(4096.0f32, 4096.0f32), (1024.0, 1024.0), (4096.0, 2048.0), (2048.0, 4096.0)] {
        for z in 0..5 {
            for r in 0..4 {
                let (cc, _cam) = with_camera(w, d, true);
                cc.zoom.set(z);
                cc.rotation.set(r);
                cc.update_camera_zoom_and_rotation_params();
                let (near, far) = original_planes(&cc, w, d);
                assert_eq!(cc.near_clip_distance.get().to_bits(), near.to_bits(), "near: {w} x {d}, ({z}, {r})");
                assert_eq!(cc.far_clip_distance.get().to_bits(), far.to_bits(), "far: {w} x {d}, ({z}, {r})");
                for t in targets(w, d) {
                    cc.view_target_position.set(t);
                    cc.update_camera_position_params();
                    let (eye, anchor) = original_eye_and_anchor(&cc, t);
                    assert_eq!(bits(cc.camera_position.get()), bits(eye), "eye: {w} x {d}, ({z}, {r}), {t:?}");
                    assert_eq!(bits(cc.target.get()), bits(anchor), "anchor: {w} x {d}, ({z}, {r}), {t:?}");
                }
            }
        }
    }
}

/// Behaviour: the region view's camera, whose size is the whole region's (here 16 x 16 and 10 x 6 units, past
/// 4096 m), keeps the original's clip planes, eye and plane anchor to the bit at every zoom and rotation, with the
/// target moved in the screen plane as the region view moves it.
/// Why: the region view scrolls its target along the screen's right and up axes, so the target always stands
/// `target_distance / cos(pitch)` in front of the eye and the original's place serves every region; only an open
/// city's view, whose target runs over the ground, needs the clearance.
#[test]
fn region_camera_keeps_the_original_place() {
    for (w, d) in [(16384.0f32, 16384.0f32), (10240.0, 6144.0)] {
        for z in 0..5 {
            for r in 0..4 {
                let (cc, _cam) = with_camera(w, d, false);
                cc.zoom.set(z);
                cc.rotation.set(r);
                cc.update_camera_zoom_and_rotation_params();
                let (near, far) = original_planes(&cc, w, d);
                assert_eq!(cc.near_clip_distance.get().to_bits(), near.to_bits(), "near: {w} x {d}, ({z}, {r})");
                assert_eq!(cc.far_clip_distance.get().to_bits(), far.to_bits(), "far: {w} x {d}, ({z}, {r})");
                cc.view_target_position.set([512.0, 0.0, 512.0]);
                cc.update_camera_position_params();
                let (right, up) = (cc.view_row0.get(), cc.view_row1.get());
                for (a, b) in [(0.0f32, 0.0f32), (8000.0, -3000.0), (20000.0, 9000.0)] {
                    let t: [f32; 3] = std::array::from_fn(|i| right[i] * a - up[i] * b);
                    cc.view_target_position.set(t);
                    cc.update_camera_position_params();
                    let (eye, anchor) = original_eye_and_anchor(&cc, t);
                    assert_eq!(bits(cc.camera_position.get()), bits(eye), "eye: {w} x {d}, ({z}, {r}), {t:?}");
                    assert_eq!(bits(cc.target.get()), bits(anchor), "anchor: {w} x {d}, ({z}, {r}), {t:?}");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The zoomed-out levels below zoom 1 of a giant city.

/// A message server for the view-change messages a zoom sends, and no view utilities (no scroll bounds), for as
/// long as it lives.
struct ZoomWorld;

impl ZoomWorld {
    fn enter() -> Self {
        let ms2 = framework::message2::MessageServer2::new() as Rc<dyn MessageServer2Interface>;
        ::av_iface::prelude::ctx().set_ms2(Some(ms2));
        ::av_iface::prelude::ctx().set_view_utilities(None);
        ZoomWorld
    }
}

impl Drop for ZoomWorld {
    fn drop(&mut self) {
        ::av_iface::prelude::ctx().set_ms2(None);
    }
}

/// The camera of an open `width` x `depth` city with its view target at the city's centre and the zoom-1 view
/// worked out.
fn open_city_at_centre(width: f32, depth: f32) -> (Rc<CameraControlImpl>, Rc<RefCell<::av_scene3d::camera::Camera>>) {
    let (cc, cam) = with_camera(width, depth, true);
    cc.view_target_position.set([width / 2.0, 0.0, depth / 2.0]);
    cc.update_camera_position(0);
    (cc, cam)
}

/// The width and height (metres) of the camera's orthographic view.
fn view_size(cam: &RefCell<::av_scene3d::camera::Camera>) -> (f32, f32) {
    let v = cam.borrow().view_volume();
    (v[1] - v[0], v[3] - v[2])
}

/// The zoom, magnification and virtual zoom of the camera.
fn zoom_state(cc: &CameraControlImpl) -> (i32, f32, i32) {
    (cc.zoom.get(), cc.custom_magnification.get(), cc.get_virtual_zoom())
}

/// Behaviour: the number of zoomed-out levels below zoom 1 follows the open city's longer side: none up to 256
/// cells (4096 m), one up to 512 cells (8192 m), two past that, whatever the shape.
/// Why: only a giant city (past the original's largest) gets levels
/// below the original's farthest zoom; a 512-cell city fits one level twice as wide, the whole-region and 640-cell
/// cities need a view four times as wide to be seen whole.
#[test]
fn overview_levels_follow_the_city_side() {
    for (w, d, levels) in [
        (1024.0f32, 1024.0f32, 0),
        (4096.0, 4096.0, 0),
        (4096.0, 1024.0, 0),
        (4112.0, 4096.0, 1),
        (4096.0, 4112.0, 1),
        (8192.0, 8192.0, 1),
        (8192.0, 1024.0, 1),
        (8208.0, 4096.0, 2),
        (10240.0, 6144.0, 2),
        (6144.0, 10240.0, 2),
        (16384.0, 16384.0, 2),
        (f32::NAN, f32::NAN, 0),
    ] {
        assert_eq!(large_city_overview_levels(w, d), levels, "{w} x {d}");
    }
}

/// Behaviour: the zoomed-out levels of a city side counted in cells: none up to the original's largest city (256
/// cells), one up to twice that, two past it; the metre form agrees with it for every whole number of cells.
/// Why: port-only; the levels depend on the city's size only, whatever let the city be that large.
#[test]
fn overview_levels_follow_the_city_side_in_cells() {
    for (cells, levels) in
        [(0u32, 0), (64, 0), (256, 0), (257, 1), (300, 1), (512, 1), (513, 2), (1024, 2), (u32::MAX, 2)]
    {
        assert_eq!(overview_levels_for_city_side(cells), levels, "{cells} cells");
    }
    for cells in [1u32, 64, 255, 256, 257, 511, 512, 513, 1024] {
        let side = f32::from(u16::try_from(cells).unwrap()) * 16.0;
        assert_eq!(large_city_overview_levels(side, 16.0), overview_levels_for_city_side(cells), "{cells} cells");
        assert_eq!(large_city_overview_levels(16.0, side), overview_levels_for_city_side(cells), "{cells} cells");
    }
}

/// Behaviour: the camera of an open city of an original size (64, 128 and 256 cells a side, square or not) keeps
/// `min_zoom` at 0 and refuses every zoom below zoom 1: `zoom_out`, `set_zoom(-1)` and `set_zoom_and_rotation(-1)`
/// answer false and leave the zoom, the magnification and the view alone; stepping in and out runs through the
/// original's zooms 0 to 4 and the virtual zoom 5 (zoom 4 at magnification 2) with the original's scroll speeds.
/// Why: the zoomed-out levels exist only for giant cities; every original city's camera must behave as the
/// original's to the bit.
#[test]
fn original_cities_keep_min_zoom_zero() {
    let _world = ZoomWorld::enter();
    for (w, d) in [(1024.0f32, 1024.0f32), (2048.0, 2048.0), (4096.0, 4096.0), (4096.0, 2048.0)] {
        let (cc, cam) = open_city_at_centre(w, d);
        let at = format!("{w} x {d}");
        assert_eq!(cc.min_zoom.get().to_bits(), 0.0f32.to_bits(), "{at}");
        assert_eq!((cc.lowest_zoom(), cc.overview_level()), (0, 0), "{at}");
        let (mpp, size) = (cc.meters_per_pixel.get().to_bits(), view_size(&cam));
        assert!(!cc.zoom_out(), "{at}: zoomed out past zoom 1");
        assert!(!cc.set_zoom(-1.0), "{at}: set_zoom(-1)");
        assert!(!cc.set_zoom(-0.5), "{at}: set_zoom(-0.5)");
        assert!(!cc.set_zoom_and_rotation(-1, 0), "{at}: set_zoom_and_rotation(-1, 0)");
        assert_eq!(zoom_state(&cc), (0, 1.0, 0), "{at}");
        assert_eq!((cc.meters_per_pixel.get().to_bits(), view_size(&cam)), (mpp, size), "{at}");
        let steps = [(1, 1.0), (2, 1.0), (3, 1.0), (4, 1.0), (4, 2.0)];
        for (i, &(z, mag)) in steps.iter().enumerate() {
            assert!(cc.zoom_in(), "{at}: zoom in to {}", i + 1);
            assert_eq!(zoom_state(&cc), (z, mag, i32::try_from(i).unwrap() + 1), "{at}");
        }
        assert!(!cc.zoom_in(), "{at}: zoomed in past the virtual zoom 5");
        for &(z, mag) in steps.iter().rev().skip(1).chain(&[(0, 1.0)]) {
            assert!(cc.zoom_out(), "{at}: zoom out to {z}");
            assert_eq!((cc.zoom.get(), cc.custom_magnification.get()), (z, mag), "{at}");
            let speed = 100.0f32 / (1i32 << z).to_f32_lossy();
            assert_eq!(cc.current_scroll_speed().to_bits(), speed.to_bits(), "{at}: scroll speed at zoom {z}");
        }
        assert!(!cc.zoom_out(), "{at}: zoomed out past zoom 1");
    }
}

/// Behaviour: the region view's camera, sized to the whole region (here 16 x 16 units, past 4096 m) and drawn at
/// magnification 0.25, keeps `min_zoom` at 0, a virtual zoom of 0, and refuses to zoom out.
/// Why: the region view draws the region small through its magnification; only an open city's view has the
/// zoomed-out levels, so the region view's zoom is the original's.
#[test]
fn region_camera_has_no_overview_levels() {
    let _world = ZoomWorld::enter();
    let (cc, _cam) = with_camera(16384.0, 16384.0, false);
    cc.update_camera_position(0);
    cc.set_custom_magnification(0.25);
    assert_eq!(cc.min_zoom.get().to_bits(), 0.0f32.to_bits());
    assert_eq!((cc.overview_level(), cc.get_virtual_zoom(), cc.lowest_zoom()), (0, 0, 0));
    assert!(!cc.zoom_out());
    assert!(!cc.set_zoom(-1.0));
}

/// Behaviour: the camera of an open 512 x 512-cell city has `min_zoom` -1. `zoom_out` from zoom 1 reaches the level
/// -1: the zoom stays 0 (its tables, pitch and level of detail), the magnification is 0.5 and the view and the metres
/// per pixel are exactly twice zoom 1's; it scrolls twice as far; a second `zoom_out` and `set_zoom(-2)` are refused;
/// `zoom_in` comes back to zoom 1's view to the bit.
/// Why: a 512-cell city is twice the original's largest a side, so one level twice as wide as zoom 1 shows it as
/// zoom 1 shows a 256-cell city.
#[test]
fn a_512_cell_city_steps_out_one_level() {
    let _world = ZoomWorld::enter();
    let (cc, cam) = open_city_at_centre(8192.0, 8192.0);
    assert_eq!(cc.min_zoom.get(), -1.0);
    assert_eq!(cc.lowest_zoom(), -1);
    let (mpp0, (w0, h0), pitch0) = (cc.meters_per_pixel.get(), view_size(&cam), cc.pitch.get());
    assert!(cc.zoom_out(), "zoom 1 -> -1");
    assert_eq!(zoom_state(&cc), (0, 0.5, -1));
    assert_eq!(cc.meters_per_pixel.get(), 2.0 * mpp0);
    assert_eq!(view_size(&cam), (2.0 * w0, 2.0 * h0));
    assert_eq!(cc.pitch.get().to_bits(), pitch0.to_bits(), "the level keeps zoom 1's pitch");
    assert_eq!(cc.current_scroll_speed(), 200.0);
    assert!(!cc.zoom_out(), "zoomed out past -1");
    assert!(!cc.set_zoom(-2.0), "set_zoom(-2)");
    assert_eq!(zoom_state(&cc), (0, 0.5, -1));
    assert!(cc.zoom_in(), "-1 -> zoom 1");
    assert_eq!(zoom_state(&cc), (0, 1.0, 0));
    assert_eq!(cc.meters_per_pixel.get().to_bits(), mpp0.to_bits());
    assert_eq!(view_size(&cam), (w0, h0));
    assert!(cc.zoom_in(), "zoom 1 -> 2");
    assert_eq!(zoom_state(&cc), (1, 1.0, 1));
}

/// Behaviour: the cameras of open 640 x 384, 384 x 640 and 1024 x 1024-cell cities have `min_zoom` -2. Stepping out
/// from zoom 1 reaches -1 (view twice as wide, magnification 0.5) and -2 (four times, 0.25), then stops; at both
/// levels and every rotation, with the view target at the centre, the eye stands above the ground and above the
/// target, looks the classic way down at the city, and every corner, the centre and the middle of every edge of the
/// city, on the ground and 300 m up, lie in front of the eye between the near and far planes. Stepping in climbs
/// back through -1 to zoom 1 and on to the virtual zoom 5.
/// Why: these cities are past twice the original's largest; a view four times zoom 1's width shows most of a whole
/// region at once, and its wider view must neither clip the city nor turn the camera around.
#[test]
fn the_largest_cities_step_out_two_levels() {
    let _world = ZoomWorld::enter();
    for (w, d) in [(10240.0f32, 6144.0f32), (6144.0, 10240.0), (16384.0, 16384.0)] {
        let (cc, cam) = open_city_at_centre(w, d);
        let at = format!("{w} x {d}");
        assert_eq!(cc.min_zoom.get(), -2.0, "{at}");
        let (mpp0, (w0, h0)) = (cc.meters_per_pixel.get(), view_size(&cam));
        for (level, mag) in [(-1, 0.5f32), (-2, 0.25)] {
            assert!(cc.zoom_out(), "{at}: zoom out to {level}");
            assert_eq!(zoom_state(&cc), (0, mag, level), "{at}");
            let k = 1.0 / mag;
            assert_eq!(cc.meters_per_pixel.get(), k * mpp0, "{at}: metres per pixel at {level}");
            assert_eq!(view_size(&cam), (k * w0, k * h0), "{at}: view at {level}");
            assert_eq!(cc.current_scroll_speed(), 100.0 * k, "{at}: scroll speed at {level}");
            for r in [1, 2, 3, 0] {
                assert!(cc.set_rotation(r), "{at}: rotation {r}");
                assert_eq!(zoom_state(&cc), (0, mag, level), "{at}: rotation {r}");
                let (near, far) = (cc.near_clip_distance.get(), cc.far_clip_distance.get());
                let o = [cc.offset_x.get(), cc.offset_y.get(), cc.offset_z.get()];
                let len = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
                let classic = o.map(|v| -v / len);
                let fwd = cc.view_direction.get();
                let along: f32 = (0..3).map(|i| fwd[i] * classic[i]).sum();
                assert!(along > 0.9999, "{at}, {level}, rotation {r}: the camera looks along {fwd:?}");
                let eye = cc.camera_position.get();
                assert!(eye[1] > 300.0, "{at}, {level}, rotation {r}: the eye {eye:?} is not above the city");
                for p in targets(w, d) {
                    let dp = depth(&cc, p);
                    assert!(dp > near && dp < far, "{at}, {level}, rotation {r}: {p:?} at {dp} outside {near}..{far}");
                }
            }
        }
        assert!(!cc.zoom_out(), "{at}: zoomed out past -2");
        assert!(!cc.set_zoom(-3.0), "{at}: set_zoom(-3)");
        assert!(!cc.set_zoom_and_rotation(-3, 0), "{at}: set_zoom_and_rotation(-3, 0)");
        assert_eq!(zoom_state(&cc), (0, 0.25, -2), "{at}");
        let steps = [(0, 0.5, -1), (0, 1.0, 0), (1, 1.0, 1), (2, 1.0, 2), (3, 1.0, 3), (4, 1.0, 4), (4, 2.0, 5)];
        for (z, mag, virtual_zoom) in steps {
            assert!(cc.zoom_in(), "{at}: zoom in to {virtual_zoom}");
            assert_eq!(zoom_state(&cc), (z, mag, virtual_zoom), "{at}");
        }
        let mpp5 = crate::view_utilities::ViewUtilities::get_city_width_from_ortho_view(16.0, 4) / (146.0 * 2.0);
        assert_eq!(cc.meters_per_pixel.get().to_bits(), mpp5.to_bits(), "{at}: the virtual zoom 5");
    }
}

/// Behaviour: `set_zoom` and `set_zoom_and_rotation` reach the zoomed-out levels directly (as the zoom hotkeys and
/// the view's zoom limits do), the rotation applied with the zoom; a zoom of 0 from a level comes back to zoom 1 at
/// magnification 1.
/// Why: every way of setting the zoom must agree on what the levels are, so the view's zoom limits and its buttons
/// read the same virtual zoom whatever set it.
#[test]
fn set_zoom_reaches_the_levels() {
    let _world = ZoomWorld::enter();
    let (cc, _cam) = open_city_at_centre(16384.0, 16384.0);
    assert!(cc.set_zoom(-2.0));
    assert_eq!(zoom_state(&cc), (0, 0.25, -2));
    assert!(!cc.set_zoom(-2.0), "the same zoom again changes nothing");
    assert!(cc.set_zoom(0.0));
    assert_eq!(zoom_state(&cc), (0, 1.0, 0));
    assert!(cc.set_zoom_and_rotation(-1, 2));
    assert_eq!((zoom_state(&cc), cc.rotation.get()), ((0, 0.5, -1), 2));
    assert!(cc.set_zoom_and_rotation(-2, 3));
    assert_eq!((zoom_state(&cc), cc.rotation.get()), ((0, 0.25, -2), 3));
    assert!(cc.set_zoom_and_rotation(3, 3));
    assert_eq!((zoom_state(&cc), cc.rotation.get()), ((3, 1.0, 3), 3));
}

/// Behaviour: when the camera is given a smaller city while at a zoomed-out level, its `min_zoom` follows the new
/// city and a level the new city does not have comes back to the lowest it has: from -2 to -1 for a 512-cell city,
/// and to zoom 1 at magnification 1 for a 256-cell city, whose camera is then the original's.
/// Why: a view must never stay at a level below its city's `min_zoom`, where zooming in or out would skip levels
/// and an original city would be drawn at a magnification the original never uses.
#[test]
fn a_smaller_city_brings_the_view_back() {
    let _world = ZoomWorld::enter();
    let (cc, _cam) = open_city_at_centre(16384.0, 16384.0);
    assert!(cc.set_zoom(-2.0));
    cc.set_open_city_size(8192.0, 8192.0);
    assert_eq!((cc.min_zoom.get(), zoom_state(&cc)), (-1.0, (0, 0.5, -1)));
    cc.set_open_city_size(4096.0, 4096.0);
    assert_eq!((cc.min_zoom.get().to_bits(), zoom_state(&cc)), (0.0f32.to_bits(), (0, 1.0, 0)));
    assert!(!cc.zoom_out());
}

/// Behaviour: the per-zoom table index is the zoom itself for zooms 0 to 4 and the nearest of them otherwise (every
/// negative zoom reads zoom 1's entries), and a camera whose zoom were set below 0 directly works out its view
/// without a panic, with zoom 1's cell width, pitch and scroll speed.
/// Why: the zoomed-out levels keep the zoom at 0, but no table lookup may ever index past a table, whatever zoom
/// reaches it.
#[test]
fn negative_zooms_read_zoom_1_tables() {
    for (zoom, index) in
        [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 4), (-1, 0), (-2, 0), (i32::MIN, 0), (i32::MAX, 4)]
    {
        assert_eq!(zoom_table_index(zoom), index, "zoom {zoom}");
    }
    let _world = ZoomWorld::enter();
    let (cc, cam) = open_city_at_centre(16384.0, 16384.0);
    let (mpp0, size0, pitch0) = (cc.meters_per_pixel.get(), view_size(&cam), cc.pitch.get());
    for zoom in [-1, -2] {
        cc.zoom.set(zoom);
        cc.update_camera_zoom_and_rotation_params();
        cc.update_camera_position_params();
        assert_eq!(cc.meters_per_pixel.get().to_bits(), mpp0.to_bits(), "zoom {zoom}");
        assert_eq!(view_size(&cam), size0, "zoom {zoom}");
        assert_eq!(cc.pitch.get().to_bits(), pitch0.to_bits(), "zoom {zoom}");
        assert_eq!(cc.current_scroll_speed(), 100.0, "zoom {zoom}");
    }
}

/// Installs view utilities for a `width` x `depth` city seen at `rotation` (the city corners the scroll bounds are
/// built from), for as long as the guard lives.
struct CornersWorld;

impl CornersWorld {
    fn enter(width: f32, depth: f32, rotation: i32) -> Self {
        let mut v = crate::view_utilities::ViewUtilities::new();
        v.rotation = rotation;
        v.city_width = width;
        v.city_depth = depth;
        ::av_iface::prelude::ctx().set_view_utilities(Some(crate::view_utilities::ViewUtilitiesCell::new_rc(v)));
        CornersWorld
    }
}

impl Drop for CornersWorld {
    fn drop(&mut self) {
        ::av_iface::prelude::ctx().set_view_utilities(None);
    }
}

/// The view target's point on the camera plane.
fn target_on_plane(cc: &CameraControlImpl) -> Vector2 {
    let t = cc.view_target_position.get();
    let mut p = Vector2 { x: 0.0, y: 0.0 };
    cc.convert_world_point_to_camera_plane_point(&Vector3 { x: t[0], y: t[1], z: t[2] }, &mut p);
    p
}

/// Whether the segments `a`-`b` and `c`-`d` cross (touching ends do not count).
fn segments_cross(a: Vector2, b: Vector2, c: Vector2, d: Vector2) -> bool {
    let side = |p: Vector2, q: Vector2, r: Vector2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// Behaviour: on an open giant city (1024 x 1024 cells, 640 x 384 and 512 x 512), at zoom 1 and at every zoomed-out
/// level below it, in every rotation, the scroll bounds stay one simple polygon (no edge crosses another), zooming
/// out leaves the view target at the city's middle, and from there a scroll right, left, up or down moves the target
/// by exactly the asked step along that screen direction: a horizontal scroll stays horizontal.
/// Why: the bounds lift the polygon's back half by the room above the city (its tilt allowance minus half the screen
/// height in metres). At the zoomed-out levels half the screen is so many metres that the room is negative, the back
/// half dropped below the front half and the polygon folded over itself: zooming out threw the target onto the
/// fold, and from there every scroll was clamped onto the city's diagonal edges, so the camera could only move
/// diagonally.
#[test]
fn large_city_scrolls_freely_at_every_zoomed_out_level() {
    let _world = ZoomWorld::enter();
    for (w, d) in [(16384.0f32, 16384.0f32), (10240.0, 6144.0), (8192.0, 8192.0)] {
        let lowest = large_city_overview_levels(w, d).wrapping_neg();
        for level in lowest..=0 {
            for rotation in 0..4 {
                let at = format!("{w} x {d} city, level {level}, rotation {rotation}");
                let _corners = CornersWorld::enter(w, d, rotation);
                let (cc, _cam) = open_city_at_centre(w, d);
                cc.set_zoom_and_rotation(level, rotation);
                assert_eq!((cc.get_virtual_zoom(), cc.rotation.get()), (level, rotation), "{at}: the zoom is set");
                cc.view_target_position.set([w / 2.0, 0.0, d / 2.0]);
                cc.update_camera_position(1);
                let poly = cc.scroll_bounds_polygon.borrow().clone();
                assert_eq!(poly.len(), 6, "{at}");
                for i in 0..poly.len() {
                    for j in i + 2..poly.len() {
                        if i == 0 && j == poly.len() - 1 {
                            continue;
                        }
                        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                        let (c, e) = (poly[j], poly[(j + 1) % poly.len()]);
                        assert!(!segments_cross(a, b, c, e), "{at}: bounds edges {i} and {j} cross: {poly:?}");
                    }
                }
                let middle = target_on_plane(&cc);
                cc.clamp_target_to_scroll_bounds();
                let kept = target_on_plane(&cc);
                assert!(
                    (kept.x - middle.x).abs() < 1.0 && (kept.y - middle.y).abs() < 1.0,
                    "{at}: the bounds moved the city's middle from {middle:?} to {kept:?}"
                );
                let step = w.min(d) / 8.0;
                for (dx, dy) in [(step, 0.0), (-step, 0.0), (0.0, step), (0.0, -step)] {
                    let to = Vector2 { x: middle.x + dx, y: middle.y + dy };
                    let mut out = Vector2 { x: 0.0, y: 0.0 };
                    cc.clamp_scroll_to_bounds(&middle, &to, &mut out);
                    assert!(
                        (out.x - to.x).abs() < 0.01 && (out.y - to.y).abs() < 0.01,
                        "{at}: a scroll by ({dx}, {dy}) from {middle:?} ends at {out:?}, not {to:?}"
                    );
                }
            }
        }
    }
}

/// The camera of an open `width` x `depth` city at virtual zoom `level` (below 1 a zoomed-out level, 5 zoom 4 at
/// magnification 2) and `rotation`, its view target at the city's middle and its scroll bounds built while the view
/// utilities still hold a city of `stale` (as when the city opens), then the view utilities given the city's real
/// size, as the renderer does right after. The guard of the real view utilities is answered with the camera.
fn opened_over_stale_corners(
    width: f32,
    depth: f32,
    stale: [f32; 2],
    level: i32,
    rotation: i32,
) -> (Rc<CameraControlImpl>, Rc<RefCell<::av_scene3d::camera::Camera>>, CornersWorld) {
    let (cc, cam) = open_city_at_centre(width, depth);
    if level > 4 {
        cc.set_zoom_and_rotation(4, rotation);
        cc.set_zoom(level.to_f32_lossy());
    } else {
        cc.set_zoom_and_rotation(level, rotation);
    }
    assert_eq!((cc.get_virtual_zoom(), cc.rotation.get()), (level, rotation), "the zoom is set");
    let stale_world = CornersWorld::enter(stale[0], stale[1], rotation);
    cc.scroll_bounds_polygon.borrow_mut().clear();
    cc.view_target_position.set([width / 2.0, 0.0, depth / 2.0]);
    cc.update_camera_position(1);
    drop(stale_world);
    let real = CornersWorld::enter(width, depth, rotation);
    (cc, cam, real)
}

/// Behaviour: on an open giant city (1024 x 1024 cells, 640 x 384 and 512 x 512) whose scroll bounds were built while
/// the view utilities still held the 4096 m they start with, or a previous 64-cell city's size, at every zoom
/// (the zoomed-out levels, zooms 1 to 5 and the magnified zoom 6) and rotation, a scroll from the city's middle
/// toward each corner and the middle of each edge reaches it, in particular the near (bottom) corner at the closest
/// zooms.
/// Why: the view sets the camera's city size on `CityPostInit` before the renderer gives the view utilities the new
/// city's size, and the bounds built then are kept until a zoom or a turn. Read from the stale view utilities, they
/// were the original's largest city (or the previous city): the target sat outside them and could not scroll down
/// toward the giant city's near edge at all (stuck at the close zoom the city opened on).
#[test]
fn giant_city_bounds_reach_every_edge_from_the_first_frame() {
    let _world = ZoomWorld::enter();
    for (w, d) in [(16384.0f32, 16384.0f32), (10240.0, 6144.0), (8192.0, 8192.0)] {
        let lowest = large_city_overview_levels(w, d).wrapping_neg();
        for stale in [[4096.0f32, 4096.0], [1024.0, 1024.0]] {
            for level in lowest..=5 {
                for rotation in 0..4 {
                    let at = format!("{w} x {d} city, stale {stale:?}, zoom {level}, rotation {rotation}");
                    let _corners = CornersWorld::enter(w, d, rotation);
                    let (cc, _cam, _real) = opened_over_stale_corners(w, d, stale, level, rotation);
                    let middle = target_on_plane(&cc);
                    let (xs, zs) = ([0.0, w / 2.0, w], [0.0, d / 2.0, d]);
                    for (x, z) in xs.into_iter().flat_map(|x| zs.map(|z| (x, z))) {
                        let mut to = Vector2 { x: 0.0, y: 0.0 };
                        cc.convert_world_point_to_camera_plane_point(&Vector3 { x, y: 0.0, z }, &mut to);
                        let mut out = Vector2 { x: 0.0, y: 0.0 };
                        cc.clamp_scroll_to_bounds(&middle, &to, &mut out);
                        let miss = (out.x - to.x).hypot(out.y - to.y);
                        assert!(miss < 1.0, "{at}: a scroll to ({x}, {z}) ends {miss} m short, at {out:?}, not {to:?}");
                    }
                }
            }
        }
    }
}

/// Behaviour: on an open city of an original size (256 x 256 and 128 x 64 cells) whose scroll bounds were built
/// while the view utilities held another original size (4096 m, or a 64-cell city's), at every zoom and rotation
/// the bounds are, to the bit, the ones the view utilities' corners give (the original's). After a giant city (view
/// utilities still at 16384 m) they are the ones of the open city's own size.
/// Why: the original builds the bounds from the view utilities' corners, stale or not, and every original city must
/// keep that; only a size past the original's largest, which the original never has, takes the camera's own size.
#[test]
fn original_cities_keep_the_view_utilities_corners() {
    let _world = ZoomWorld::enter();
    let polygon_bits = |cc: &CameraControlImpl| -> Vec<[u32; 2]> {
        cc.scroll_bounds_polygon.borrow().iter().map(|p| [p.x.to_bits(), p.y.to_bits()]).collect()
    };
    for (w, d) in [(4096.0f32, 4096.0f32), (2048.0, 1024.0)] {
        let cases = [
            ([4096.0f32, 4096.0], [4096.0f32, 4096.0]),
            ([1024.0, 1024.0], [1024.0, 1024.0]),
            ([16384.0, 16384.0], [w, d]),
        ];
        for (stale, like) in cases {
            for zoom in 0..=5 {
                for rotation in 0..4 {
                    let at = format!("{w} x {d} city, stale {stale:?}, zoom {zoom}, rotation {rotation}");
                    let _corners = CornersWorld::enter(w, d, rotation);
                    let (cc, _cam, _real) = opened_over_stale_corners(w, d, stale, zoom, rotation);
                    let bounds = polygon_bits(&cc);
                    // The original: the same camera, its bounds read from view utilities of `like`.
                    cc.shows_open_city.set(false);
                    let _like = CornersWorld::enter(like[0], like[1], rotation);
                    cc.scroll_bounds_polygon.borrow_mut().clear();
                    cc.update_camera_position(1);
                    assert_eq!(bounds.len(), 6, "{at}");
                    assert_eq!(bounds, polygon_bits(&cc), "{at}");
                }
            }
        }
    }
}
