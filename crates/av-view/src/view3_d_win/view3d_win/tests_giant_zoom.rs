//! The view's zoom limits over the zoomed-out levels below zoom 1 of an open giant city's camera.

use super::*;
use ::av_render::camera_control::CameraControlImpl;

/// A view whose camera is the real camera control of an open `width` x `depth` city, with the zoom limits the city
/// view sets after a city opens (0 to 5). No 3D camera is attached, so a zoom changes only the control's zoom and
/// magnification.
fn view_over(width: f32, depth: f32) -> (Rc<View3DWin>, Rc<CameraControlImpl>) {
    let cc = CameraControlImpl::new();
    cc.set_open_city_size(width, depth);
    let w = View3DWin::blank();
    *w.camera.borrow_mut() = Some(cc.clone() as Rc<dyn CameraZoom>);
    w.zoom_min.set(0);
    w.zoom_max.set(5);
    (w, cc)
}

/// Behaviour: over an open city of an original size (256 x 256 and 128 x 64 cells), the view's lower zoom limit
/// stays 0: it cannot zoom out from zoom 1, a zoom below 0 is clamped to 0, and setting the limits again at zoom 1
/// changes nothing.
/// Why: the original's floor is zoom 1; the zoom buttons, the mouse wheel and the zoom keys of an original city
/// must stop there as they always did.
#[test]
fn original_cities_keep_the_floor_at_zoom_1() {
    for (width, depth) in [(4096.0f32, 4096.0f32), (2048.0, 1024.0)] {
        let (w, _cc) = view_over(width, depth);
        assert_eq!(w.zoom_floor(), 0, "{width} x {depth}");
        assert!(!w.can_zoom_out(), "{width} x {depth}");
        assert!(w.can_zoom_in(), "{width} x {depth}");
        assert_eq!((w.clamp_zoom(-1), w.clamp_zoom(-2), w.clamp_zoom(3)), (0, 0, 3), "{width} x {depth}");
        assert!(w.set_zoom_limits(0, 5), "{width} x {depth}");
    }
}

/// Behaviour: over an open 1024 x 1024-cell city (two zoomed-out levels) the view's floor of 0 reaches the camera's
/// lowest zoom, -2: the view can zoom out from zoom 1 and from -1 but not from -2, a zoom below -2 is clamped to -2,
/// and setting the limits 0 to 5 again (as the end of a drive does) keeps the view at -2. A floor above 0 (a drive
/// whose lowest zoom is 2) is kept as it is. Over a 512 x 512-cell city the floor is -1.
/// Why: the zoom-out button, the mouse wheel and the zoom-out key all ask the view, so the view's limit must let
/// them reach the giant city's zoomed-out levels, and only those.
#[test]
fn giant_cities_reach_their_zoomed_out_levels() {
    let (w, cc) = view_over(16384.0, 16384.0);
    assert_eq!(w.zoom_floor(), -2);
    assert!(w.can_zoom_out(), "zoom 1");
    assert!(cc.set_zoom(-1.0));
    assert!(w.can_zoom_out(), "-1");
    assert!(cc.set_zoom(-2.0));
    assert_eq!(cc.get_virtual_zoom(), -2);
    assert!(!w.can_zoom_out(), "-2");
    assert!(w.can_zoom_in(), "-2");
    assert_eq!((w.clamp_zoom(-5), w.clamp_zoom(-2), w.clamp_zoom(-1)), (-2, -2, -1));
    assert!(w.set_zoom_limits(0, 5));
    assert_eq!(cc.get_virtual_zoom(), -2, "the limits moved the view");
    w.zoom_min.set(1);
    assert_eq!((w.zoom_floor(), w.clamp_zoom(-2)), (1, 1));

    let (w, _cc) = view_over(8192.0, 8192.0);
    assert_eq!((w.zoom_floor(), w.clamp_zoom(-2)), (-1, -1));
}
