//! This test code exists only in Avenue: the tile frame the seamless region draws a neighbouring city in.

use super::*;
use crate::free_camera::{FreeCameraPose, FreeCameraState};
use av_iface::ViewUtilitiesInterface;

/// An orthographic `proj * view` looking straight down at the origin (row-major, OpenGL clip space).
const TOP_DOWN: [f32; 16] = [
    0.001, 0.0, 0.0, 0.0, //
    0.0, 0.0, 0.001, 0.0, //
    0.0, 0.001, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// The active city: 1024 m square, seen by the free camera.
fn active_city() -> ViewUtilities {
    let mut vu = ViewUtilities::new();
    vu.city_width = 1024.0;
    vu.city_depth = 1024.0;
    let mut cam = FreeCameraState::new();
    assert!(cam.set_aspect(16.0 / 9.0));
    let pose = FreeCameraPose { target: [512.0, 0.0, 512.0], distance: 600.0, yaw: 0.6, pitch: 0.7, roll: 0.0 };
    assert!(cam.set_pose(pose));
    vu.set_free_frustum(Some(cam.frustum()));
    vu
}

/// Behaviour: inside a tile frame the frustum boxes, row edges and box tests cover the whole tile, so a box at
/// tile-local `W_t - 1` is visible and drawn even though the tile (2048 m) is wider than the active city
/// (1024 m); the same region read in the active city's frame is clipped to 1024 m. Dropping the frame restores
/// the active city's size, port camera, capture region and free frustum exactly.
/// Why: port-only; the seamless region draws each neighbour in its own metres, and a box clipped to the active
/// city's bounds would cut every neighbour larger than the active city at the active city's size.
#[test]
fn tile_frame_is_not_city_clipped() {
    let active = active_city();
    let before = (active.city_width, active.city_depth, active.port_camera_view_proj, active.port_capture_region);
    let free_before = active.free_frustum;
    let cell = ViewUtilitiesCell::new_rc(active);
    let tile = [2048.0, 2048.0];
    let far_box = ([tile[0] - 1.0, 0.0, tile[1] - 1.0], [tile[0] - 0.5, 30.0, tile[1] - 0.5]);

    // The active city's frame with the same capture region: clipped at its own 1024 m.
    {
        let mut v = cell.borrow_mut();
        v.set_port_camera(Some(TOP_DOWN), [0.0, 400.0]);
        v.port_capture_region = Some([0.0, 0.0, tile[0], tile[1]]);
    }
    assert_eq!(cell.draw_frustum_box().1[0], 1024.0, "the active frame clips to the active city");
    cell.borrow_mut().set_port_camera(None, [0.0; 2]);

    {
        let _frame = enter_tile_frame(&cell, tile, TOP_DOWN, [-50.0, 600.0]);
        let (min, max) = cell.draw_frustum_box();
        assert_eq!((min[0], min[2], max[0], max[2], max[1]), (0.0, 0.0, tile[0], tile[1], 600.0));
        let (min, max) = cell.view_frustum_box();
        assert_eq!((min[0], min[2], max[0], max[2]), (0.0, 0.0, tile[0], tile[1]));
        let edges = cell.draw_frustum_edges();
        assert_eq!((edges.edge1_origin[0], edges.edge2_origin[0]), (0.0, tile[0]), "every row spans the tile");
        assert!(cell.is_bounding_box_in_view_frustum(&far_box.0, &far_box.1), "the tile's far corner is drawn");
        assert!(cell.borrow().is_bounding_box_in_draw_frustum(&far_box.0, &far_box.1));
        assert!(cell.borrow().free_frustum().is_none(), "the world-space free frustum is set aside");
        assert!(!cell.is_bounding_box_in_view_frustum(&[3000.0, 0.0, 3000.0], &[3001.0, 1.0, 3001.0]));
    }

    let v = cell.borrow();
    assert_eq!((v.city_width, v.city_depth, v.port_camera_view_proj, v.port_capture_region), before);
    assert_eq!(v.free_frustum, free_before, "the free frustum is back");
    assert_eq!(v.port_camera_slab, [0.0; 2]);
}

/// Behaviour: a panic inside a tile frame still restores the active city's frame.
/// Why: port-only; a neighbour's draw must never leave the active city culled in a neighbour's frame.
#[test]
fn tile_frame_restores_on_panic() {
    let cell = ViewUtilitiesCell::new_rc(active_city());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _frame = enter_tile_frame(&cell, [4096.0, 512.0], TOP_DOWN, [0.0, 100.0]);
        panic!("a tile draw failed");
    }));
    assert!(unwound.is_err());
    let v = cell.borrow();
    assert_eq!((v.city_width, v.city_depth), (1024.0, 1024.0));
    assert!(v.port_camera_view_proj.is_none() && v.port_capture_region.is_none());
    assert!(v.free_frustum.is_some());
}
