//! The world extent: while the neighbouring cities are drawn around the open city, the clip planes reach every one
//! of them; without an extent the planes are the original's, bit for bit.
use super::*;
use crate::free_camera::{OrthoCameraPose, WORLD_EXTENT_HEIGHTS_M, world_extent_corners};

/// A large city: the original holds every city side to at least 4096 m in its planes, so the neighbours of a smaller
/// one would never leave them.
const CITY: f32 = 4096.0;

fn with_camera() -> (Rc<CameraControlImpl>, Rc<RefCell<::av_scene3d::camera::Camera>>) {
    let cc = CameraControlImpl::new();
    let cam = Rc::new(RefCell::new(::av_scene3d::camera::Camera::new()));
    cam.borrow_mut().set_viewport(1280.0, 720.0);
    *cc.camera.borrow_mut() = Some(cam.clone() as Rc<dyn ControlCamera>);
    cc.viewport_width.set(1280);
    cc.viewport_height.set(720);
    cc.city_width.set(CITY);
    cc.city_depth.set(CITY);
    cc.target_distance.set(8192.0);
    (cc, cam)
}

/// The clip planes and the projection, as bits.
fn planes(cc: &CameraControlImpl, cam: &RefCell<::av_scene3d::camera::Camera>) -> (u32, u32, [u32; 16]) {
    let proj = cam.borrow_mut().projection_matrix().map(f32::to_bits);
    (cc.near_clip_distance.get().to_bits(), cc.far_clip_distance.get().to_bits(), proj)
}

/// Every view the classic camera has: zoom and rotation.
fn views() -> impl Iterator<Item = (i32, i32)> {
    (0..5).flat_map(|z| (0..4).map(move |r| (z, r)))
}

/// Behaviour: with no world extent, or after one is set and cleared, the classic and orthographic clip planes and
/// projection are the original's bit for bit at every zoom and rotation, and the free camera's far plane is its
/// lens's. Why: the original computes its planes from the city alone; without the neighbouring cities drawn, and in
/// every deterministic run, nothing may differ from it.
#[test]
fn extent_none_is_vanilla() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::test_support::horizon_on();
    for (z, r) in views() {
        let (vanilla, vcam) = with_camera();
        vanilla.zoom.set(z);
        vanilla.rotation.set(r);
        vanilla.update_camera_zoom_and_rotation_params();
        let (cc, cam) = with_camera();
        cc.zoom.set(z);
        cc.rotation.set(r);
        cc.set_world_extent(Some([-4.0 * CITY, -4.0 * CITY, 5.0 * CITY, 5.0 * CITY]));
        cc.update_camera_zoom_and_rotation_params();
        assert_ne!(planes(&cc, &cam), planes(&vanilla, &vcam), "the extent widens the planes at ({z}, {r})");
        cc.set_world_extent(None);
        cc.update_camera_zoom_and_rotation_params();
        assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "classic planes at ({z}, {r})");

        let pose = OrthoCameraPose {
            target: [512.0, 0.0, 512.0],
            yaw: cc.classic_yaw_f32(r),
            pitch: crate::free_camera::classic_pitch(z),
            zoom_stage: Some(u8::try_from(z + 1).unwrap()),
            zoom_mult: 1.0,
        };
        vanilla.update_ortho_zoom_and_rotation_params(&pose);
        cc.update_ortho_zoom_and_rotation_params(&pose);
        assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "orthographic planes at ({z}, {r})");
    }
    let (cc, _) = with_camera();
    cc.set_world_extent(Some([0.0, 0.0, f32::NAN, 10.0]));
    assert_eq!(cc.world_extent.get(), None, "a broken extent is no extent");
    let free = cc.free_camera.borrow();
    assert_eq!(free.effective_far().to_bits(), free.lens().far.to_bits());
}

/// The depth of `p` from the camera along its view direction.
fn depth(cc: &CameraControlImpl, p: [f32; 3]) -> f32 {
    let (eye, fwd) = (cc.camera_position.get(), cc.view_direction.get());
    (0..3).map(|i| (p[i] - eye[i]) * fwd[i]).sum()
}

/// Behaviour: with the world extent of a region two cities deep around the open city, every corner of every
/// neighbouring city's world box lies between the near and far planes at every zoom and rotation and wherever the
/// view target scrolls inside the open city, for the classic and orthographic views alike; the original's planes
/// leave some of them out. The free camera's far plane reaches the farthest corner too.
/// Why: a neighbour cut by a clip plane shows a straight hole in the landscape that moves with the camera.
#[test]
fn extent_planes_contain_all_tiles() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::test_support::horizon_on();
    let extent = [-2.0 * CITY, -2.0 * CITY, 3.0 * CITY, 3.0 * CITY];
    let tiles: Vec<[f32; 4]> = (-2..3)
        .flat_map(|y| (-2..3).map(move |x| (x, y)))
        .filter(|&(x, y)| (x, y) != (0, 0))
        .map(|(x, y)| {
            let (x0, z0) = (CITY * f32::from(i8::try_from(x).unwrap()), CITY * f32::from(i8::try_from(y).unwrap()));
            [x0, z0, x0 + CITY, z0 + CITY]
        })
        .collect();
    let targets = [[0.0, 0.0, 0.0], [512.0, 120.0, 512.0], [CITY, 300.0, 0.0], [CITY, 0.0, CITY], [0.0, 50.0, CITY]];
    let mut vanilla_misses = 0;
    for (z, r) in views() {
        let (cc, _) = with_camera();
        cc.zoom.set(z);
        cc.rotation.set(r);
        let pose = OrthoCameraPose {
            target: [512.0, 0.0, 512.0],
            yaw: cc.classic_yaw_f32(r),
            pitch: crate::free_camera::classic_pitch(z),
            zoom_stage: Some(u8::try_from(z + 1).unwrap()),
            zoom_mult: 1.0,
        };
        for extent in [None, Some(extent)] {
            cc.set_world_extent(extent);
            for ortho in [false, true] {
                if ortho {
                    cc.update_ortho_zoom_and_rotation_params(&pose);
                } else {
                    cc.update_camera_zoom_and_rotation_params();
                }
                let (near, far) = (cc.near_clip_distance.get(), cc.far_clip_distance.get());
                for target in targets {
                    cc.view_target_position.set(target);
                    cc.update_camera_position_params();
                    for corner in tiles.iter().flat_map(|t| world_extent_corners(*t)) {
                        let d = depth(&cc, corner);
                        let inside = d >= near && d <= far;
                        if extent.is_some() {
                            assert!(
                                inside,
                                "({z}, {r}, ortho {ortho}) target {target:?} corner {corner:?}: {d} not in {near}..{far}"
                            );
                        } else if !inside {
                            vanilla_misses += 1;
                        }
                    }
                }
            }
        }
        let free = cc.free_camera.borrow();
        let eye = free.eye();
        let farthest = world_extent_corners(extent)
            .iter()
            .map(|c| (0..3).map(|i| (c[i] - eye[i]).powi(2)).sum::<f32>().sqrt())
            .fold(0.0, f32::max);
        assert!(free.effective_far() >= farthest, "free camera far plane at ({z}, {r})");
    }
    assert!(vanilla_misses > 0, "the original's planes cut some neighbour: the test must see the difference");
    assert!(WORLD_EXTENT_HEIGHTS_M[1] > WORLD_EXTENT_HEIGHTS_M[0]);
}

/// Behaviour: while the region horizon is not drawn (inside a thumbnail scope, with the mod off, in a deterministic
/// run) the classic and orthographic clip planes and projection are the original's bit for bit at every zoom and
/// rotation, although a world extent is still set; once the scope ends, setting the same extent again widens the
/// planes of an initialised camera at once.
/// Why: the city's region view thumbnails are drawn while the neighbouring cities stay set around the open city,
/// and a saved thumbnail must be the original's; wider planes change the depth precision of every pixel.
#[test]
fn extent_is_vanilla_while_the_horizon_is_not_drawn() {
    let extent = [-4096.0, -4096.0, 5120.0, 5120.0];
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::test_support::horizon_on();
    for (z, r) in views() {
        let (vanilla, vcam) = with_camera();
        vanilla.zoom.set(z);
        vanilla.rotation.set(r);
        vanilla.update_camera_zoom_and_rotation_params();
        let pose = OrthoCameraPose {
            target: [512.0, 0.0, 512.0],
            yaw: vanilla.classic_yaw_f32(r),
            pitch: crate::free_camera::classic_pitch(z),
            zoom_stage: Some(u8::try_from(z + 1).unwrap()),
            zoom_mult: 1.0,
        };
        let (cc, cam) = with_camera();
        cc.zoom.set(z);
        cc.rotation.set(r);
        cc.set_world_extent(Some(extent));
        for scope in ["thumbnail", "deterministic"] {
            let _scope: Box<dyn std::any::Any> = match scope {
                "thumbnail" => Box::new(framework::extension::render_scope::ThumbnailScope::enter()),
                _ => Box::new(framework::clock::deterministic_on_this_thread(true)),
            };
            assert!(!crate::horizon_rules::active());
            cc.update_camera_zoom_and_rotation_params();
            vanilla.update_camera_zoom_and_rotation_params();
            assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "{scope}: classic planes at ({z}, {r})");
            cc.update_ortho_zoom_and_rotation_params(&pose);
            vanilla.update_ortho_zoom_and_rotation_params(&pose);
            assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "{scope}: orthographic planes at ({z}, {r})");
        }
        assert_eq!(cc.world_extent.get(), Some(extent), "the extent stays set through the scope");
    }

    // An initialised camera whose planes were computed inside a thumbnail scope widens them again as soon as the
    // horizon is drawn and the same extent is set (once per frame by the region scene).
    let (vanilla, vcam) = with_camera();
    vanilla.initialized.set(1);
    vanilla.update_camera_position(1);
    let (cc, cam) = with_camera();
    cc.initialized.set(1);
    cc.set_world_extent(Some(extent));
    let widened = planes(&cc, &cam);
    assert_ne!(widened, planes(&vanilla, &vcam), "the extent widens the planes of an initialised camera");
    {
        let _thumbnail = framework::extension::render_scope::ThumbnailScope::enter();
        cc.update_camera_position(1);
        assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "the thumbnail's planes are the original's");
        cc.set_world_extent(Some(extent));
        assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "setting the extent inside the scope keeps them");
    }
    cc.set_world_extent(Some(extent));
    assert_eq!(planes(&cc, &cam), widened, "the same extent widens the planes again after the scope");
    cc.set_world_extent(None);
    assert_eq!(planes(&cc, &cam), planes(&vanilla, &vcam), "no extent gives the original's planes back");
}

/// Behaviour: with a world extent set, the orthographic camera at its lowest pitch and farthest zoom keeps the
/// ground (y = 0) under both top corners of the viewport between its near and far planes, at every rotation and
/// wherever the view target lies in the open city, so the background grid reaches the top of the screen.
/// Why: at a low pitch the top of the view meets the ground far past the region; a far plane short of that point
/// cuts the grid in a straight horizontal line, and nothing is drawn above it, so the sky and clouds there are
/// never cleared and the line slices them.
#[test]
fn ortho_far_plane_reaches_the_ground_under_the_top_of_the_view() {
    use crate::free_camera::{ORTHO_PITCH_MIN, ORTHO_ZOOM_MULT_MIN};
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::test_support::horizon_on();
    // The open city in a corner of its region, with neighbours only to one side: some rotations look out past the
    // region's edge, where the extent ends long before the ground under the top of the view.
    let extent = [0.0, 0.0, 2.0 * CITY, 2.0 * CITY];
    let targets = [[0.0, 0.0, 0.0], [CITY * 0.5, 400.0, CITY * 0.5], [CITY, 300.0, 0.0], [CITY, 0.0, CITY]];
    for r in 0..4 {
        for target in targets {
            let (cc, _) = with_camera();
            cc.rotation.set(r);
            cc.set_world_extent(Some(extent));
            let pose = OrthoCameraPose {
                target,
                yaw: cc.classic_yaw_f32(r),
                pitch: ORTHO_PITCH_MIN,
                zoom_stage: Some(1),
                zoom_mult: ORTHO_ZOOM_MULT_MIN,
            };
            cc.view_target_position.set(target);
            cc.update_ortho_zoom_and_rotation_params(&pose);
            cc.update_camera_position_params();
            let (near, far) = (cc.near_clip_distance.get(), cc.far_clip_distance.get());
            let mpp = cc.meters_per_pixel.get();
            let half = [cc.viewport_width.get() as f32 * 0.5 * mpp, cc.viewport_height.get() as f32 * 0.5 * mpp];
            let (eye, fwd) = (cc.camera_position.get(), cc.view_direction.get());
            let (right, up) = (cc.view_row0.get(), cc.view_row1.get());
            assert!(fwd[1] < 0.0, "the camera looks down");
            for side in [-1.0f32, 1.0] {
                let origin: [f32; 3] = std::array::from_fn(|i| eye[i] + half[1] * up[i] + side * half[0] * right[i]);
                let t = -origin[1] / fwd[1];
                assert!(
                    t >= near && t <= far,
                    "rotation {r}, target {target:?}: the ground under the top corner {side} lies at depth {t}, \
                     outside {near}..{far}"
                );
            }
        }
    }
}

/// Behaviour: the clip planes reach the world extent once a rule asks for the horizon
/// (the edge walls off, or a city backdrop), and keep the original's with the default rules.
/// Why: a mod draws the region around the city through the rule values, and the planes
/// must reach what it draws; with no mod they are the original's.
#[test]
fn the_horizon_rules_reach_the_extent() {
    use framework::extension::RuleSet;
    let _live = framework::clock::deterministic_on_this_thread(false);
    let extent = Some([-4.0 * CITY, -4.0 * CITY, 5.0 * CITY, 5.0 * CITY]);
    {
        let _rules = crate::test_support::publish_rules(RuleSet::default());
        assert_eq!(CameraControlImpl::reached_extent(extent), None);
    }
    for rules in [
        RuleSet { region_edge_walls: false, ..RuleSet::default() },
        RuleSet { city_backdrop: true, ..RuleSet::default() },
    ] {
        let _rules = crate::test_support::publish_rules(rules);
        assert_eq!(CameraControlImpl::reached_extent(extent), extent);
    }
}
