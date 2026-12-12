//! Covers the Free and Orthographic culling paths and the retained static scene, which are specific to this port. The visible-container-rect and terrain draw-rect queries only understand the classic rotation's orthographic view, so a free camera must pass its real frustum to them. The retained scene is only recaptured when the static city has changed.
use super::*;
use crate::free_camera::{FreeCameraPose, FreeCameraState};
use crate::view_utilities::{ViewUtilities, ViewUtilitiesCell, port_frustum_slab_points};

/// A free camera looking at (2048, 0, 2048) from 900 m at 35 degrees of pitch and a yaw between
/// the classic ones, 16:9: its right half is what the classic culling used to drop.
fn free_camera() -> FreeCameraState {
    let mut fc = FreeCameraState::default();
    fc.set_aspect(16.0 / 9.0);
    let pose = FreeCameraPose {
        target: [2048.0, 0.0, 2048.0],
        distance: 900.0,
        yaw: 0.6,
        pitch: 35f32.to_radians(),
        ..fc.pose()
    };
    assert!(fc.set_pose(pose));
    fc
}

/// The ground (y = 0) under NDC `(x, y)` of a row-major `view_proj`, if the ray reaches it
/// between the near and far planes.
fn ground_hit(view_proj: &[f32; 16], x: f64, y: f64) -> Option<[f32; 3]> {
    let inv = crate::free_camera::invert4(&view_proj.map(f64::from))?;
    let un = |z: f64| {
        let v = [x, y, z, 1.0];
        let r = |i: usize| (0..4).map(|k| inv[4 * i + k] * v[k]).sum::<f64>();
        let w = r(3);
        [r(0) / w, r(1) / w, r(2) / w]
    };
    let (a, b) = (un(-1.0), un(1.0));
    if (a[1] > 0.0) == (b[1] > 0.0) {
        return None;
    }
    let t = a[1] / (a[1] - b[1]);
    #[allow(clippy::cast_possible_truncation)]
    Some([0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as f32))
}

/// Every ground point seen through a 9x9 grid of the viewport, both halves.
fn visible_ground(view_proj: &[f32; 16]) -> Vec<(f64, [f32; 3])> {
    let mut out = Vec::new();
    for i in 0..9 {
        for j in 0..9 {
            let (x, y) = (-1.0 + 0.25 * f64::from(i), -1.0 + 0.25 * f64::from(j));
            if let Some(p) = ground_hit(view_proj, x, y) {
                out.push((x, p));
            }
        }
    }
    out
}

/// The view utilities of a renderer at classic zoom 2 / rotation `rot` (the fixed view the quad
/// grid lives in), with the port camera `view_proj` installed.
fn renderer_with_port_camera(view_proj: Option<[f32; 16]>, rot: i32) -> Rc<Render3D> {
    let r = Render3D::new();
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    {
        let mut v = cell.borrow_mut();
        let yaw = -0.392_699_1 + rot.to_f32_lossy() * std::f32::consts::FRAC_PI_2;
        let pitch = 0.698_131_7f32;
        v.rotation = rot;
        v.sin_yaw = (-yaw).sin();
        v.cos_yaw = yaw.cos();
        v.sin_pitch = pitch.sin();
        v.cos_pitch = pitch.cos();
        v.city_width = 4096.0;
        v.city_depth = 4096.0;
        v.set_port_camera(view_proj, [-16.0, 640.0]);
    }
    r.st.borrow_mut().quad_grid_width = 8192.0;
    r.st.borrow_mut().container_offset_x = [4096.0; 4];
    r.st.borrow_mut().container_offset_y = [4096.0; 4];
    r
}

/// Behaviour: the polytope of a Free camera's frustum cut by the altitude slab holds every ground
/// point the camera sees, on both halves of the screen.
/// Why: the half-black Free view: the right half was culled by the classic rotation's frustum.
#[test]
fn free_frustum_slab_covers_the_whole_perspective_view() {
    let vp = free_camera().view_proj();
    let pts = port_frustum_slab_points(&vp, [-16.0, 640.0]);
    assert!(!pts.is_empty());
    let (mut lo, mut hi) = ([f32::MAX; 2], [-f32::MAX; 2]);
    for p in &pts {
        lo = [lo[0].min(p[0]), lo[1].min(p[2])];
        hi = [hi[0].max(p[0]), hi[1].max(p[2])];
    }
    let seen = visible_ground(&vp);
    assert!(seen.iter().any(|(x, _)| *x > 0.5) && seen.iter().any(|(x, _)| *x < -0.5), "both halves see ground");
    for (x, p) in seen {
        assert!(
            p[0] >= lo[0] - 0.5 && p[0] <= hi[0] + 0.5 && p[2] >= lo[1] - 0.5 && p[2] <= hi[1] + 0.5,
            "ndc x {x}: {p:?} outside {lo:?}..{hi:?}"
        );
    }
}

/// Behaviour: with a port camera, `GetVisibleContainerRect` (both frustum types) is the real
/// frustum's: every seen ground point's container coordinates (as `WorldToContainerRect` makes
/// them) are inside, for a perspective view and for an orthographic one yawed between the classic
/// rotations. Without one (Classic) the port rectangle does not exist.
/// Why: the half-black Free view and the vanished Orthographic buildings.
#[test]
fn port_container_rect_covers_free_and_orthographic_views() {
    let free = free_camera().view_proj();
    let mut ortho = ::av_scene3d::camera::Camera::new();
    ortho.init();
    ortho.set_viewport(1280.0, 720.0);
    ortho.set_ortho(-900.0, 900.0, -500.0, 500.0, 10.0, 9000.0);
    ortho.set_position([2048.0 + 1500.0 * 0.6f32.cos(), 1400.0, 2048.0 + 1500.0 * 0.6f32.sin()]);
    ortho.look_at([2048.0, 0.0, 2048.0], [0.0, 1.0, 0.0]);
    let proj = *ortho.projection_matrix();
    let rc = Rc::new(RefCell::new(ortho));
    let probe = Render3D::new();
    *probe.camera.borrow_mut() = Some(camera_from_any(&rc));
    let ortho_vp = port_mul4(&proj, &probe.port_camera_view_and_proj().unwrap().0);
    for (name, vp) in [("free", free), ("ortho", ortho_vp)] {
        for rot in 0..4 {
            let r = renderer_with_port_camera(Some(vp), rot);
            let rect = r.get_visible_container_rect(1);
            r.draw_frustum_rect_valid.set(0);
            assert_eq!(r.get_visible_container_rect(2), rect, "{name}: view and draw types agree");
            let cell = r.view_utilities_obj.borrow().clone().unwrap();
            let v = cell.borrow();
            let ri = rot.wrap::<usize>();
            let seen = visible_ground(&vp);
            assert!(seen.len() > 40, "{name}: most of the screen sees ground");
            for (x, p) in seen {
                let mut q = p;
                v.project_point_to_fixed_view_coordinates(&mut q);
                let (cx, cy) =
                    (r.st.rd(|s| s.container_offset_x)[ri] + q[0], r.st.rd(|s| s.container_offset_y)[ri] - q[1]);
                assert!(
                    cx >= rect[0] && cx <= rect[2] && cy >= rect[1] && cy <= rect[3],
                    "{name} rot {rot} ndc x {x}: ({cx}, {cy}) outside {rect:?}"
                );
            }
        }
    }
    let classic = renderer_with_port_camera(None, 0);
    assert_eq!(classic.port_camera_container_rect(), None, "Classic keeps the original rectangle");
}

/// Behaviour: the terrain's draw and view frustum (box z range and the two 2D edges) cover every
/// ground point a Free camera sees and no row is culled by height; back in Classic the fields are
/// the original's again.
/// Why: `ComputeDrawRectsForDrawFrustum` cuts each terrain row with the two edges; the classic
/// edges dropped half of a perspective view.
#[test]
fn terrain_frustum_follows_the_port_camera() {
    use av_iface::ViewUtilitiesInterface as _;
    let vp = free_camera().view_proj();
    let r = renderer_with_port_camera(Some(vp), 1);
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    let face: &ViewUtilitiesCell = &cell;
    for (min, max, e) in [
        (face.draw_frustum_box().0, face.draw_frustum_box().1, face.draw_frustum_edges()),
        (face.view_frustum_box().0, face.view_frustum_box().1, face.view_frustum_edges()),
    ] {
        assert!(e.plane[1] > 0.0 && e.plane[3] / e.plane[1] > 1.0e20, "no height culling");
        let (xa, xb) = (e.edge1_origin[0].min(e.edge2_origin[0]), e.edge1_origin[0].max(e.edge2_origin[0]));
        // The terrain only exists inside the city (the box is cut to it, as the classic one).
        let inside = |p: &[f32; 3]| (0.0..=4096.0).contains(&p[0]) && (0.0..=4096.0).contains(&p[2]);
        for (x, p) in visible_ground(&vp).into_iter().filter(|(_, p)| inside(p)) {
            assert!(p[2] >= min[2] - 0.5 && p[2] <= max[2] + 0.5, "ndc x {x}: z {} outside the rows", p[2]);
            assert!(p[0] >= xa - 0.5 && p[0] <= xb + 0.5, "ndc x {x}: x {} outside the edges", p[0]);
        }
    }
    let mut v = cell.borrow_mut();
    v.draw_edge1_origin = [1.0, 2.0];
    v.draw_box_city_max.z = 77.0;
    v.set_port_camera(None, [0.0; 2]);
    drop(v);
    assert_eq!(face.draw_frustum_edges().edge1_origin, [1.0, 2.0]);
    assert_eq!(face.draw_frustum_box().1[2], 77.0);
}

/// Slot `key` of `r` (it must exist).
fn slot(r: &Render3D, key: u64) -> PortStaticSlotState {
    r.port_static_slot(key).expect("slot")
}

/// The slot of the classic camera at `zoom` / `rotation`.
fn classic(zoom: i32, rotation: i32) -> u64 {
    port_static_slot_key(CameraMode::Classic, zoom, rotation)
}

/// Behaviour: the retained static scenes are marked stale (major) by full redraws that are not a
/// port camera move (fog, lighting: `ForceFullRedraw`) and by on-screen dirty rectangles of at
/// least a quarter of the viewport; a smaller on-screen rectangle is a minor change, an off-screen
/// one none; a port camera's own full view update keeps them clean. A slot never captured needs a
/// capture. Every slot is marked: the city is shared by every zoom and rotation.
/// Why: orbit, tilt and smooth zoom must replay the scene from VRAM, but a changed city must be
/// captured again; a small change must not force a capture mid-move.
#[test]
fn static_scene_dirty_tracking() {
    let r = Render3D::new();
    let (a, b) = (classic(1, 0), classic(3, 2));
    assert!(r.port_static_slot_dirty(a), "starts dirty: nothing captured yet");
    let captured = |failed: bool| {
        let mut s = r.port_static_slots.borrow_mut();
        s.insert(a, PortStaticSlotState::captured([0.0; 4], !failed));
        s.insert(b, PortStaticSlotState::captured([0.0; 4], true));
    };
    captured(true);
    r.port_camera_full_view_update(|| r.do_full_view_update(4));
    assert!(r.full_view_update.get(), "the camera move still redraws");
    assert!(!slot(&r, a).dirty && slot(&r, a).capture_failed, "a camera move keeps the scene");
    r.full_view_update.set(false);

    Render3DInterface::set_view_fog_enabled(&*r, true);
    assert!(slot(&r, a).dirty && !slot(&r, a).capture_failed, "fog");
    assert!(slot(&r, b).dirty, "fog: every slot");
    captured(false);
    r.full_view_update.set(false);

    Render3DInterface::set_lighting_enabled(&*r, false);
    assert!(slot(&r, a).dirty && slot(&r, b).dirty, "lighting");
    captured(false);
    r.full_view_update.set(false);

    r.st.borrow_mut().viewport_width = 100;
    r.st.borrow_mut().viewport_height = 100;
    r.add_dirty_rectangle(1, [200, 0, 300, 100], None, 0);
    assert!(!slot(&r, a).dirty && !slot(&r, a).minor_dirty, "off the viewport: nothing");
    r.add_dirty_rectangle(1, [0, 0, 10, 10], None, 0);
    assert!(!slot(&r, a).dirty && slot(&r, a).minor_dirty && slot(&r, b).minor_dirty, "a small rectangle: minor");
    captured(false);
    r.add_dirty_rectangle(1, [-50, -50, 50, 50], None, 0);
    assert!(slot(&r, a).dirty, "a quarter of the viewport (after clamping): major");
    captured(false);
    r.full_view_update.set(false);
    r.st.borrow_mut().processing_model_changes = true;
    r.add_dirty_rectangle(1, [0, 0, 100, 100], None, 0);
    r.do_full_view_update(4);
    assert!(!slot(&r, a).dirty, "inside a model-change batch the queue classifies");
    r.st.borrow_mut().processing_model_changes = false;
    r.full_view_update.set(false);

    r.port_camera_full_view_update(|| r.do_full_view_update(4));
    assert!(!slot(&r, a).dirty && !slot(&r, b).dirty, "again a camera move");
}

/// Behaviour: the capture region is the visible region grown by 40% of its longer side (160..384
/// world units) and cut to the city; the replay check compares the visible region cut to the
/// city, so a view reaching past the city edge still replays.
/// Why: a perspective view toward the horizon always reaches past the city; it must not capture
/// again every frame; the old fixed 1024 m pad turned a 400 x 300 m view into the whole 2 km city
/// (277-334 ms per capture).
#[test]
fn capture_region_and_containment() {
    assert_eq!(port_static_capture_pad(&[0.0, 0.0, 400.0, 300.0]), 128.0, "small view: the minimum");
    assert_eq!(port_static_capture_pad(&[0.0, 0.0, 500.0, 800.0]), 200.0, "25% of the longer side");
    assert_eq!(port_static_capture_pad(&[0.0, 0.0, 5000.0, 10.0]), 224.0, "the maximum");
    assert_eq!(port_static_capture_pad(&[10.0, 10.0, 0.0, 0.0]), 128.0, "inverted: the minimum");
    let city = [2048.0, 2048.0];
    let small = port_static_capture_region(&[1000.0, 1000.0, 1400.0, 1300.0], city);
    assert_eq!(small, [872.0, 872.0, 1528.0, 1428.0], "a 400 x 300 m view no longer takes the whole city");
    let vis = [600.0, 700.0, 1400.0, 1500.0];
    assert_eq!(port_static_capture_region(&vis, city), [400.0, 500.0, 1600.0, 1700.0]);
    let big = [4096.0, 4096.0];
    let cap = port_static_capture_region(&vis, big);
    assert_eq!(cap, [400.0, 500.0, 1600.0, 1700.0]);
    assert_eq!(port_static_capture_region(&[-100.0, -100.0, 300.0, 300.0], city), [0.0, 0.0, 428.0, 428.0]);
    assert!(port_region_contains(&cap, &port_clip_region_to_city(&vis, big)));
    let orbit = [vis[0] + 100.0, vis[1] - 50.0, vis[2] + 100.0, vis[3] - 50.0];
    assert!(port_region_contains(&cap, &port_clip_region_to_city(&orbit, big)), "a small orbit replays");
    let far = [3000.0, 3000.0, 3800.0, 3800.0];
    assert!(!port_region_contains(&cap, &port_clip_region_to_city(&far, big)), "a far pan captures again");
    let horizon = [-50_000.0, -50_000.0, 50_000.0, 50_000.0];
    let whole = port_static_capture_region(&horizon, city);
    assert!(port_region_contains(&whole, &port_clip_region_to_city(&horizon, city)));
    let outside = port_clip_region_to_city(&[-900.0, -900.0, -100.0, -100.0], city);
    assert!(port_region_contains(&cap, &outside), "nothing of the city visible: nothing to recapture");
    let _ = ViewUtilities::new();
}

/// A test model: world bounds, custom data, properties 0 and draw attributes 0 (so
/// `UpdateGridElementObjectFlags` gives no backing-store flags: a dynamic model).
struct TestModel {
    data: Cell<*mut std::ffi::c_void>,
    bounds: BoundingBox,
}

impl Object for TestModel {}

impl ModelInstanceInterface for TestModel {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        None
    }
    fn set_owner(&self, _: Option<&Rc<dyn Object>>) {}
    fn get_custom_data(&self) -> *mut std::ffi::c_void {
        self.data.get()
    }
    fn set_custom_data(&self, v: *mut std::ffi::c_void) {
        self.data.set(v);
    }
    fn get_bounds(&self, b: &mut BoundingBox) {
        *b = self.bounds;
    }
    fn get_world_bounds(&self, b: &mut BoundingBox) {
        *b = self.bounds;
    }
    fn get_transform(&self, _: &mut av_api::Transform) {}
    fn set_transform(&self, _: &av_api::Transform) {}
    fn pick(&self, _: &mut av_api::PickContext) -> bool {
        false
    }
    fn draw(&self, _: &av_api::DrawContext, _: bool) -> bool {
        true
    }
    fn get_properties(&self) -> i32 {
        0
    }
    fn set_properties(&self, _: i32) {}
    fn get_draw_attributes(&self) -> [u32; 5] {
        [0; 5]
    }
    fn set_draw_attributes(&self, _: &mut av_api::DrawAttributeWords) {}
    fn get_sort_value(&self, v: &mut u32) {
        *v = 0;
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_api::ResModelInterface>> {
        None
    }
}

/// A model whose world box spans `[x, x + 10] x [0, 10] x [z, z + 10]`.
fn model_at(x: f32, z: f32) -> Rc<dyn ModelInstanceInterface> {
    let mut b = BoundingBox::default();
    b.min.x = x;
    b.min.z = z;
    b.max.x = x + 10.0;
    b.max.y = 10.0;
    b.max.z = z + 10.0;
    Rc::new(TestModel { data: Cell::new(std::ptr::null_mut()), bounds: b })
}

/// The slot [`renderer_with_grid`] captured.
const KEY: u64 = 0;

/// A renderer with an empty quad grid, inside a full view update (so `ProcessModelChangeQueue`
/// queues no dirty rectangle), with a clean retained scene over `[0, 0, 100, 100]` in slot
/// [`KEY`] (classic, zoom 0, rotation 0).
fn renderer_with_grid() -> Rc<Render3D> {
    let r = Render3D::new();
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.full_view_update.set(true);
    assert_eq!(classic(0, 0), KEY);
    r.port_static_slots.borrow_mut().insert(KEY, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    r
}

/// Clears slot `key`'s dirty marks.
fn clean(r: &Render3D, key: u64) {
    let mut s = r.port_static_slots.borrow_mut();
    let st = s.get_mut(&key).unwrap();
    st.dirty = false;
    st.minor_dirty = false;
}

/// Adds `m` to the grid of `r` with flags `fa`, as model insertion does.
fn add_to_grid(r: &Render3D, m: &Rc<dyn ModelInstanceInterface>, fa: u16) -> Rc<GridElement3DData> {
    let mut b = BoundingBox::default();
    m.get_world_bounds(&mut b);
    let ge = Rc::new(GridElement3DData {
        base: ::av_lib::quad_grid::GridElementBase::default(),
        model: RefCell::new(Some(m.clone())),
        bounds: Cell::new(b),
    });
    m.set_custom_data(Rc::as_ptr(&ge) as *mut std::ffi::c_void);
    let mut g = r.quad_grid.borrow_mut();
    let g = g.as_mut().unwrap();
    g.set_grid_rect_for_element(&rect_f([10.0, 10.0, 20.0, 20.0]), &ge.base);
    let er: ::av_lib::quad_grid::GridElementRef = ge.clone();
    assert!(g.add_element(&er, 1));
    ge.set_fa(fa);
    ge
}

/// `m` queued with `change` as `QueueModelChange` leaves it (flag 0x10, the queue item).
fn queue(r: &Render3D, ge: &GridElement3DData, m: &Rc<dyn ModelInstanceInterface>, change: i32) {
    ge.set_fa(ge.fa() | 0x10);
    let old_bounds = ge.bounds.get();
    r.model_change_queue.borrow_mut().push(ModelChangeQueueItem { model: Some(m.clone()), change, old_bounds });
}

/// Behaviour: in live play, a flags change (5) of a dynamic model (flag 8 stays off) and changes
/// of static models outside the retained region leave the retained static scene valid; fewer than
/// 64 static changes inside it are minor, 64 or more major.
/// Why: measured with `AVENUE_FRAME_LOG=1`, the queue held 1..45 items every frame (cars, automata,
/// off-screen props) and the blanket mark re-captured the whole scene every frame (0% replay).
#[test]
fn model_changes_dirty_the_static_scene_by_kind_and_region() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_grid();
    let car = model_at(20.0, 20.0);
    let ge = add_to_grid(&r, &car, 4);
    queue(&r, &ge, &car, 5);
    r.process_model_change_queue();
    assert_eq!(ge.fa() & 0x18, 0, "still dynamic");
    assert!(!slot(&r, KEY).dirty && !slot(&r, KEY).minor_dirty, "a dynamic model: nothing");

    let far = model_at(500.0, 500.0);
    let ge = add_to_grid(&r, &far, 4 | 8);
    queue(&r, &ge, &far, 3);
    r.process_model_change_queue();
    assert!(!slot(&r, KEY).dirty && !slot(&r, KEY).minor_dirty, "outside the region: nothing");

    let near = model_at(30.0, 30.0);
    let ge = add_to_grid(&r, &near, 4 | 8);
    queue(&r, &ge, &near, 3);
    r.process_model_change_queue();
    assert!(!slot(&r, KEY).dirty && slot(&r, KEY).minor_dirty, "one static change inside: minor");
    clean(&r, KEY);

    let many: Vec<_> = (0..PORT_STATIC_MAJOR_HITS)
        .map(|i| {
            let m = model_at(i.to_f32_lossy(), 40.0);
            let ge = add_to_grid(&r, &m, 4 | 8);
            (m, ge)
        })
        .collect();
    for (m, ge) in &many {
        queue(&r, ge, m, 3);
    }
    r.process_model_change_queue();
    assert!(slot(&r, KEY).dirty, "64 static changes inside: major");
    clean(&r, KEY);

    r.port_static_slots.borrow_mut().get_mut(&KEY).unwrap().hits = PORT_STATIC_MAJOR_HITS - 1;
    r.port_flush_static_hits();
    assert!(!slot(&r, KEY).dirty && slot(&r, KEY).minor_dirty, "63: minor");
}

/// Behaviour: a minor change replays while the camera moves and within the cooldown of the last
/// capture, and is captured again once the camera stands still after it; a clean scene always
/// replays.
/// Why: an animated prop must neither stall an orbit nor cost a capture per frame, yet a
/// standing view must show it.
#[test]
fn minor_changes_replay_while_moving_and_refresh_when_still() {
    let now = std::time::Instant::now();
    let old = now.checked_sub(std::time::Duration::from_secs(1)).unwrap();
    assert!(port_static_replay_allowed(false, false, Some(old)), "clean: replay");
    assert!(port_static_replay_allowed(true, true, Some(old)), "minor, moving: replay");
    assert!(port_static_replay_allowed(true, false, Some(now)), "minor, still, cooling down: replay");
    assert!(!port_static_replay_allowed(true, false, Some(old)), "minor, still, cooled: capture");
    assert!(!port_static_replay_allowed(true, false, None), "minor, never captured: capture");
}

/// Behaviour: in live play during a full view update, removing a model that is in the backing store, and the insert's change 0, leave the same flags, grid membership and custom data as queueing them and processing the deferred change queue. No queue item is created. A change inside the retained region still counts for the static scene.
/// Why: a zoom or rotation commit inserts and removes tens of thousands of models. Queue items, `Rc` clones and a second removal were pure overhead there.
#[test]
fn full_view_update_bypass_matches_the_queue() {
    framework::clock::set_deterministic(false);
    // Remove: the queue (change 1) and the bypass.
    let q = renderer_with_grid();
    let mq = model_at(30.0, 30.0);
    let geq = add_to_grid(&q, &mq, 4 | 8);
    queue(&q, &geq, &mq, 1);
    q.process_model_change_queue();
    let b = renderer_with_grid();
    let mb = model_at(30.0, 30.0);
    let geb = add_to_grid(&b, &mb, 4 | 8);
    assert!(b.remove_model_impl(Some(&mb)));
    assert!(b.model_change_queue.borrow().is_empty(), "nothing queued");
    assert_eq!(geb.fa(), geq.fa());
    assert!(mb.get_custom_data().is_null() && mq.get_custom_data().is_null());
    let count = |r: &Render3D| r.quad_grid.borrow().as_ref().unwrap().element_count;
    assert_eq!((count(&b), count(&q)), (0, 0), "both left the grid");
    let in_grid = |r: &Render3D, ge: &Rc<GridElement3DData>| {
        let g = r.quad_grid.borrow();
        g.as_ref()
            .unwrap()
            .quadrants
            .iter()
            .flatten()
            .any(|qd| qd.elements().iter().any(|e| std::ptr::eq(e.grid_element(), &raw const ge.base)))
    };
    assert!(!in_grid(&b, &geb) && !in_grid(&q, &geq));

    // Insert: the queue (change 0) and the bypass.
    let mq = model_at(30.0, 30.0);
    let geq = add_to_grid(&q, &mq, 4);
    queue(&q, &geq, &mq, 0);
    q.process_model_change_queue();
    let mb = model_at(30.0, 30.0);
    let geb = add_to_grid(&b, &mb, 4);
    b.port_insert_bypass(&geb, &*mb);
    assert_eq!(geb.fa(), geq.fa());
    assert_eq!(geb.fa() & 0x18, 8, "in the backing store, not queued");
    assert_eq!(count(&b), count(&q));
    assert!(in_grid(&b, &geb) && in_grid(&q, &geq));

    // Both bypassed changes were inside the region: classified at the next static draw.
    assert_eq!(slot(&b, KEY).hits, 2);
    b.port_flush_static_hits();
    assert!(slot(&b, KEY).minor_dirty && !slot(&b, KEY).dirty);

    // Outside a full view update the original's queue is used.
    let mc = model_at(30.0, 30.0);
    let gec = add_to_grid(&b, &mc, 4 | 8);
    b.full_view_update.set(false);
    assert!(b.remove_model_impl(Some(&mc)));
    assert_eq!(gec.fa() & 0x10, 0x10, "queued");
    assert_eq!(b.model_change_queue.borrow().len(), 1);
    b.clear_model_change_queue();
}

/// Test render options: the backing store up to zoom 5.
struct TestOptions;

impl RenderOptions for TestOptions {
    fn clip_rect_enabled(&self) -> bool {
        false
    }
    fn backing_store_zoom_limits(&self) -> [i32; 3] {
        [5; 3]
    }
    fn backing_store_max_zoom(&self) -> i32 {
        5
    }
    fn f7d0(&self) -> bool {
        false
    }
    fn f450(&self) -> bool {
        false
    }
}

/// A [`PortStaticSceneDriver`] holding the set of slots it was told to keep, and recording every
/// capture and replay call.
#[derive(Default)]
struct TestDriver {
    slots: RefCell<std::collections::HashSet<u64>>,
    replayed: RefCell<Vec<u64>>,
    captured: RefCell<Vec<u64>>,
    /// The offscreen captures (slot, byte cap).
    offscreen: RefCell<Vec<(u64, u64)>>,
    /// How many more captures of a slot are declined (over their byte cap).
    decline: RefCell<std::collections::HashMap<u64, u32>>,
    current: Cell<u64>,
    /// The bytes a slot's scene takes (unlisted slots: none), and the current capture's cap.
    sizes: RefCell<std::collections::HashMap<u64, u64>>,
    cap: Cell<u64>,
    /// The camera projection told last, and the one each capture began under.
    projection: Cell<Option<[[f32; 4]; 4]>>,
    capture_projections: RefCell<Vec<Option<[[f32; 4]; 4]>>>,
    /// The slots of every batched replay, one entry per batch.
    batches: RefCell<Vec<Vec<u64>>>,
    /// Slots whose replay is refused although they are resident.
    refuse_replay: RefCell<std::collections::HashSet<u64>>,
    /// The replay distance limit told last.
    max_distance: Cell<Option<f32>>,
    /// How long each capture takes.
    capture_time: Cell<std::time::Duration>,
}

impl PortStaticSceneDriver for TestDriver {
    fn begin_static_scene_capture(&self, _: [[f32; 4]; 4]) {}
    fn end_static_scene_capture(&self) -> bool {
        false
    }
    fn has_retained_static_scene(&self) -> bool {
        self.slots.borrow().contains(&0)
    }
    fn invalidate_static_scene(&self) {
        self.slots.borrow_mut().clear();
    }
    fn replay_static_scene(&self, _: [[f32; 4]; 4], _: [[f32; 4]; 4]) -> bool {
        false
    }
    fn begin_static_scene_capture_slot(&self, slot: u64, _: [[f32; 4]; 4]) {
        self.slots.borrow_mut().insert(slot);
        self.captured.borrow_mut().push(slot);
        self.capture_projections.borrow_mut().push(self.projection.get());
        self.current.set(slot);
        self.cap.set(u64::MAX);
    }
    fn retained_static_scene_bytes(&self) -> u64 {
        self.slots.borrow().iter().filter_map(|k| self.sizes.borrow().get(k).copied()).sum()
    }
    fn set_static_scene_projection(&self, proj: Option<[[f32; 4]; 4]>) {
        self.projection.set(proj);
    }
    fn begin_static_scene_capture_slot_offscreen(&self, slot: u64, view: [[f32; 4]; 4], max_bytes: u64) {
        self.offscreen.borrow_mut().push((slot, max_bytes));
        self.begin_static_scene_capture_slot(slot, view);
        self.cap.set(max_bytes);
    }
    fn end_static_scene_capture_slot(&self) -> bool {
        std::thread::sleep(self.capture_time.get());
        let slot = self.current.get();
        if self.sizes.borrow().get(&slot).is_some_and(|&bytes| bytes > self.cap.get()) {
            self.slots.borrow_mut().remove(&slot);
            return false;
        }
        let mut decline = self.decline.borrow_mut();
        match decline.get_mut(&slot) {
            Some(n) if *n > 0 => {
                *n -= 1;
                self.slots.borrow_mut().remove(&slot);
                false
            }
            _ => true,
        }
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        self.slots.borrow().contains(&slot)
    }
    fn invalidate_static_scene_slot(&self, slot: u64) {
        self.slots.borrow_mut().remove(&slot);
    }
    fn replay_static_scene_slot(&self, slot: u64, _: [[f32; 4]; 4], _: [[f32; 4]; 4]) -> bool {
        if self.slots.borrow().contains(&slot) && !self.refuse_replay.borrow().contains(&slot) {
            self.replayed.borrow_mut().push(slot);
            true
        } else {
            false
        }
    }
    fn replay_static_scene_slots(&self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        self.batches.borrow_mut().push(slots.iter().map(|s| s.slot).collect());
        slots.iter().map(|s| self.replay_static_scene_slot(s.slot, s.view, s.proj)).collect()
    }
    fn set_static_scene_max_distance(&self, metres: Option<f32>) {
        self.max_distance.set(metres);
    }
}

/// Behaviour: a zoom change or a rotation change keeps every captured slot clean, and ends the pending swaps of the slots it leaves.
/// Why: the city is the same at every zoom and rotation. Going back to a zoom must replay its scene from VRAM instead of capturing it again.
#[test]
fn slots_survive_zoom_and_rotation_changes() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    *r.options.borrow_mut() = Some(Rc::new(TestOptions) as Rc<dyn RenderOptions>);
    let (z1, z2, z2r1) = (classic(1, 0), classic(2, 0), classic(2, 1));
    for k in [z1, z2, z2r1] {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    }
    r.port_begin_zoom_swap(1, 0);
    assert!(slot(&r, z1).swap_pending);
    r.do_view_zoom_change3(1, 0, 2, 0);
    assert_eq!(r.port_static_slot_key_now(), z2);
    r.do_view_rotation_change2(2, 0, 2, 1);
    assert_eq!(r.port_static_slot_key_now(), z2r1);
    r.do_view_zoom_change3(2, 1, 1, 1);
    for k in [z1, z2, z2r1] {
        let st = slot(&r, k);
        assert!(!st.dirty && !st.minor_dirty && !st.capture_failed && !st.swap_pending, "slot {k:#x} kept");
    }
}

/// Behaviour: inside a zoom model swap scope (`port_zoom_model_swap`, what the model background
/// loader opens around `LoadOccupantModelsForZoomAndRotation`), inserts and removes count only for
/// the swap's own slot, and not at all while that slot's swap is pending; outside the scope (a
/// city edit) the same changes count for every slot.
/// Why: swapping models between zoom levels does not change the city: it must not throw away the
/// resident scenes of the other zooms.
#[test]
fn zoom_swaps_count_only_for_their_slot() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_grid();
    let other = classic(1, 0);
    r.port_static_slots.borrow_mut().insert(other, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    let swap_hits = |r: &Render3D| (slot(r, KEY).swap_hits, slot(r, other).swap_hits);

    let m = model_at(30.0, 30.0);
    let ge = add_to_grid(&r, &m, 4);
    {
        let _swap = r.port_zoom_model_swap(1, 0);
        assert_eq!(r.st.rd(|s| s.port_zoom_model_swap), Some(other));
        r.port_insert_bypass(&ge, &*m);
    }
    assert_eq!(r.st.rd(|s| s.port_zoom_model_swap), None, "the scope ends");
    assert_eq!(swap_hits(&r), (0, 1), "only the swap's slot");

    // Even >= 64 incremental background swaps on an already-captured slot coalesce to minor_dirty
    // (never major dirty), preventing 60-frame re-capture storms during 3D orbit/zoom loading.
    r.port_static_slots.borrow_mut().get_mut(&other).unwrap().swap_hits = PORT_STATIC_MAJOR_HITS * 2;
    r.port_flush_static_hits();
    assert!(!slot(&r, other).dirty && slot(&r, other).minor_dirty, "background swaps coalesce to minor_dirty");
    clean(&r, other);

    // A queued change made inside the scope keeps its tag until the queue runs.
    r.full_view_update.set(false);
    let m2 = model_at(40.0, 40.0);
    let ge2 = add_to_grid(&r, &m2, 4);
    {
        let _swap = r.port_zoom_model_swap(1, 0);
        r.queue_model_change(&ge2, &m2, 0, ge2.bounds.get());
    }
    r.process_model_change_queue();
    assert!(r.st.borrow().port_swap_queued.is_empty());
    assert!(!slot(&r, KEY).dirty && !slot(&r, KEY).minor_dirty, "the current zoom's scene is kept");
    assert!(slot(&r, other).minor_dirty, "the swap's slot sees its own models");
    clean(&r, other);

    // A pending swap: its slot is already on screen, its swaps count nowhere.
    r.full_view_update.set(true);
    r.port_begin_zoom_swap(1, 0);
    let m3 = model_at(50.0, 50.0);
    let ge3 = add_to_grid(&r, &m3, 4);
    {
        let _swap = r.port_zoom_model_swap(1, 0);
        r.port_insert_bypass(&ge3, &*m3);
    }
    r.port_flush_static_hits();
    for k in [KEY, other] {
        assert!(!slot(&r, k).dirty && !slot(&r, k).minor_dirty, "pending swap: slot {k:#x} kept");
    }
    r.port_end_zoom_swap(1, 0);
    assert!(!slot(&r, other).swap_pending);
}

/// Behaviour: a city edit (64 static changes in one batch outside any swap scope) marks every
/// slot whose region it reaches dirty, whatever its zoom or rotation.
/// Why: every resident scene shows the same city; an edit must be seen at every zoom.
#[test]
fn a_city_edit_dirties_every_slot() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_grid();
    let (z1, z4r3) = (classic(1, 0), classic(4, 3));
    for k in [z1, z4r3] {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    }
    let many: Vec<_> = (0..PORT_STATIC_MAJOR_HITS)
        .map(|i| {
            let m = model_at(i.to_f32_lossy(), 40.0);
            let ge = add_to_grid(&r, &m, 4 | 8);
            (m, ge)
        })
        .collect();
    for (m, ge) in &many {
        queue(&r, ge, m, 3);
    }
    r.process_model_change_queue();
    for k in [KEY, z1, z4r3] {
        assert!(slot(&r, k).dirty, "slot {k:#x} dirty");
    }
}

/// Behaviour: `port_has_cached_zoom_scene` (live play) is true only for a slot that is clean
/// (neither dirty, slightly stale nor refused), still held by the driver, and whose region covers
/// the needed region within 1 m.
/// Why: the model background loader then skips the zoom's blocking commit and replays the scene;
/// any doubt must fall back to the commit (the original's behaviour).
#[test]
fn cached_zoom_scene_needs_a_clean_resident_covering_slot() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let key = classic(2, 1);
    let needed = [10.0, 10.0, 90.0, 90.0];
    assert!(!r.port_has_cached_zoom_scene_for(2, 1, &needed), "no slot");
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([10.5, 10.5, 90.5, 90.5], true));
    assert!(!r.port_has_cached_zoom_scene_for(2, 1, &needed), "no driver");
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    assert!(!r.port_has_cached_zoom_scene_for(2, 1, &needed), "the driver does not hold it");
    drv.slots.borrow_mut().insert(key);
    assert!(r.port_has_cached_zoom_scene_for(2, 1, &needed), "resident, covering within 1 m");
    assert!(!r.port_has_cached_zoom_scene_for(2, 0, &needed), "another rotation");
    assert!(!r.port_has_cached_zoom_scene_for(2, 1, &[0.0, 0.0, 90.0, 90.0]), "not covering");
    // Minor-dirty slots (animated props in a living city) still serve instant VRAM replay on
    // return zoom; only major-dirty or refused slots fall back to a blocking commit.
    let mut minor = PortStaticSlotState::captured([10.5, 10.5, 90.5, 90.5], true);
    minor.minor_dirty = true;
    r.port_static_slots.borrow_mut().insert(key, minor);
    assert!(r.port_has_cached_zoom_scene_for(2, 1, &needed), "minor_dirty still serves VRAM replay");
    for mark in [0, 2] {
        let mut st = PortStaticSlotState::captured([10.5, 10.5, 90.5, 90.5], mark != 2);
        st.dirty = mark == 0;
        r.port_static_slots.borrow_mut().insert(key, st);
        assert!(!r.port_has_cached_zoom_scene_for(2, 1, &needed), "mark {mark}");
    }
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([10.5, 10.5, 90.5, 90.5], true));
    r.port_static_forget_all();
    assert!(drv.slots.borrow().is_empty() && r.port_static_slots.borrow().is_empty(), "the city closed");
    set_port_static_scene_driver(None);
}

/// Behaviour: while a resident zoom's background swap is pending (and for
/// `PORT_SWAP_TERRAIN_GRACE_DRAWS` draws after it ends) a `TerrainRedisplayed` (0x870bc918)
/// rectangle is dropped; the swap counters start at zero at each swap and are reset when taken;
/// deterministic runs never drop it.
/// Why: the swap's cells post the message asynchronously; its dirty rectangle partially redrew the
/// half-swapped grid over the replayed scene in spiral order and marked every slot stale.
#[test]
fn terrain_redisplay_is_dropped_during_a_resident_zoom_swap() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let key = classic(2, 0);
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    assert!(!r.port_terrain_redisplay_suppressed(), "no swap");
    r.st.borrow_mut().port_swap_stats = PortSwapStats { partial_updates: 3, dirty_rects: 2, terrain_suppressed: 1 };
    r.port_begin_zoom_swap(2, 0);
    assert_eq!(r.st.rd(|s| s.port_swap_stats), PortSwapStats::default(), "each swap counts from zero");
    assert!(r.port_any_swap_pending() && r.port_terrain_redisplay_suppressed());
    r.port_count_swap(|st| st.partial_updates += 1);
    r.port_end_zoom_swap(2, 0);
    assert!(!r.port_any_swap_pending());
    assert!(r.port_terrain_redisplay_suppressed(), "late message of the swap's last cells");
    r.port_count_swap(|st| st.partial_updates += 1);
    assert_eq!(r.port_take_swap_stats().partial_updates, 1, "counted only while pending");
    assert_eq!(r.port_take_swap_stats(), PortSwapStats::default(), "taken: reset");
    r.st.borrow_mut().port_swap_grace = 0;
    r.st.borrow_mut().port_swap_grace_window = None;
    assert!(!r.port_terrain_redisplay_suppressed(), "grace over");
    r.port_begin_zoom_swap(2, 0);
    framework::clock::set_deterministic(true);
    assert!(!r.port_terrain_redisplay_suppressed(), "deterministic: the original's dirty rectangle");
    framework::clock::set_deterministic(false);
}

/// Behaviour: a day/night lighting step (`port_lighting_full_view_update`, which forces a full redraw) still redraws the view. In live play with a driver and a lit static view, it keeps every resident slot clean. Without a driver, with lighting off, or in deterministic runs, it marks every slot stale as `ForceFullRedraw` does.
/// Why: the step changes only the global light, which replays apply on the GPU. Wiping every zoom's scene each few visual minutes made the next zoom capture again.
#[test]
fn a_lighting_step_keeps_every_resident_slot() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let (a, b) = (classic(1, 0), classic(4, 2));
    let capture_all = || {
        for k in [a, b] {
            r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
        }
        r.full_view_update.set(false);
    };
    let stale = |r: &Render3D| [a, b].map(|k| slot(r, k).dirty);
    let lm = crate::lighting_manager::LightingManager::new();
    *r.lighting_manager.borrow_mut() = Some(lm as Rc<dyn LightingManagerInterface>);
    r.st.borrow_mut().lighting_enabled = true;

    capture_all();
    r.port_lighting_full_view_update();
    assert_eq!(stale(&r), [true, true], "no driver: the original's full redraw");

    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv as Rc<dyn PortStaticSceneDriver>));
    capture_all();
    r.port_lighting_full_view_update();
    assert!(r.full_view_update.get(), "the view is still redrawn");
    assert_eq!(stale(&r), [false, false], "every resident slot kept");

    r.st.borrow_mut().lighting_enabled = false;
    capture_all();
    r.port_lighting_full_view_update();
    assert_eq!(stale(&r), [true, true], "unlit static view: nothing to relight");
    r.st.borrow_mut().lighting_enabled = true;

    framework::clock::set_deterministic(true);
    capture_all();
    r.port_lighting_full_view_update();
    assert_eq!(stale(&r), [true, true], "deterministic: ForceFullRedraw");
    framework::clock::set_deterministic(false);
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play with a driver and a lit static view, a lighting step that keeps the
/// day/night state keeps every resident slot clean, while a step where `is_night()` flips
/// (nightfall or dawn) marks every slot stale once, in Classic, Free and Orthographic. A single
/// scene is captured again whole, a slot whose zoom swap is pending included (it is captured once
/// the swap ends); a split scene has every part marked stale and is refreshed by parts. This
/// includes the first nightfall right after a daytime capture. A closed city forgets the day/night
/// state its scenes were lit with.
/// Why: at the flip the terrain rebuilds its night lighting and water colour tables, the model
/// maker drops its caches, and night props, streetlights and bridges toggle. In the Day/Night cycle
/// no `MSG_NIGHT_CHANGE_DONE` follows, so the relit replays kept showing the daytime city.
#[test]
fn a_day_night_flip_marks_every_resident_slot_stale() {
    framework::clock::set_deterministic(false);
    let layout = PortTileLayout::new([0.0, 0.0, 4096.0, 4096.0], 9).expect("a split");
    for mode in [CameraMode::Classic, CameraMode::Free, CameraMode::Orthographic] {
        let r = renderer_with_classic_view(1);
        set_mode(&r, mode);
        let drv = Rc::new(TestDriver::default());
        set_port_static_scene_driver(Some(drv as Rc<dyn PortStaticSceneDriver>));
        let lm = crate::lighting_manager::LightingManager::new();
        *r.lighting_manager.borrow_mut() = Some(lm.clone() as Rc<dyn LightingManagerInterface>);
        r.st.borrow_mut().lighting_enabled = true;
        let key = |zoom, rotation| port_static_slot_key(mode, zoom, rotation);
        let (a, b, pending, split) = (key(1, 0), key(4, 2), key(3, 1), key(2, 3));
        let capture_all = || {
            let mut slots = r.port_static_slots.borrow_mut();
            for k in [a, b, pending] {
                slots.insert(k, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
            }
            slots.get_mut(&pending).unwrap().swap_pending = true;
            let mut st = PortStaticSlotState::captured([0.0, 0.0, 4096.0, 4096.0], true);
            st.tiles = Some(layout);
            slots.insert(split, st);
            drop(slots);
            r.full_view_update.set(false);
        };
        // The whole scenes marked for a whole capture, and the split scene marked stale by parts.
        let stale = |r: &Render3D| {
            let st = slot(r, split);
            let by_parts = !st.dirty && st.minor_dirty && st.parts_dirty == layout.all_mask();
            let kept = !st.dirty && !st.minor_dirty && st.parts_dirty == 0;
            ([a, b, pending].map(|k| slot(r, k).dirty), if by_parts { Some(true) } else { kept.then_some(false) })
        };
        let set_night = |night: bool| lm.st.borrow_mut().night = night;

        r.port_draw_static(&*r.dc());
        assert_eq!(r.st.rd(|s| s.port_last_static_night), Some(false), "{mode:?}: seeded by the first draw");
        capture_all();
        set_night(true);
        r.port_lighting_full_view_update();
        assert!(r.full_view_update.get(), "{mode:?}: the view is still redrawn");
        assert_eq!(stale(&r), ([true; 3], Some(true)), "{mode:?}: the first nightfall after a daytime capture");
        assert!(slot(&r, pending).swap_pending, "{mode:?}: the pending swap still ends");

        capture_all();
        r.port_lighting_full_view_update();
        assert_eq!(stale(&r), ([false; 3], Some(false)), "{mode:?}: a night step: relit replays");

        set_night(false);
        capture_all();
        r.port_lighting_full_view_update();
        assert_eq!(stale(&r), ([true; 3], Some(true)), "{mode:?}: dawn");

        capture_all();
        r.port_lighting_full_view_update();
        assert_eq!(stale(&r), ([false; 3], Some(false)), "{mode:?}: a day step: relit replays");

        r.port_static_forget_all();
        set_night(true);
        r.port_draw_static(&*r.dc());
        capture_all();
        r.port_lighting_full_view_update();
        assert_eq!(stale(&r), ([false; 3], Some(false)), "{mode:?}: a reopened city captured at night: no flip");
        set_port_static_scene_driver(None);
    }
}

/// Behaviour: nightfall on a split scene marks every part stale without marking the scene dirty, and the next draws
/// capture the stale parts a few at a time within the refresh budget until every one is captured again at night; a
/// scene too small to split is still captured again whole.
/// Why: the flip marked every scene dirty, and a dirty split scene captures all its parts in one draw past the refresh
/// budget (16 tiles and the ground parts, each 9-34 ms on a large city): a frame of hundreds of milliseconds at every
/// nightfall and dawn. The original lights the city in a gradual wave of small batches.
#[test]
fn a_day_night_flip_refreshes_a_split_scene_part_by_part() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let lm = crate::lighting_manager::LightingManager::new();
    *r.lighting_manager.borrow_mut() = Some(lm.clone() as Rc<dyn LightingManagerInterface>);
    r.st.borrow_mut().lighting_enabled = true;
    r.st.borrow_mut().port_last_static_night = Some(false);
    let small = classic(4, 2);
    r.port_static_slots.borrow_mut().insert(small, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    lm.st.borrow_mut().night = true;
    r.port_lighting_full_view_update();
    assert!(r.full_view_update.get(), "the view is still redrawn");
    let st = slot(&r, key);
    assert!(!st.dirty && st.minor_dirty, "the split scene is only slightly stale");
    assert_eq!(st.parts_dirty, layout.all_mask(), "every part is stale");
    assert!(slot(&r, small).dirty, "a single small scene is captured again whole");

    drv.capture_time.set(std::time::Duration::from_millis(3));
    let mut captured = std::collections::BTreeSet::new();
    for draw in 0..layout.parts() {
        age(&r, key);
        r.port_draw_static(&*r.dc());
        let n = drv.captured.borrow().len();
        assert!((1..layout.parts()).contains(&n), "draw {draw}: a few parts within the budget, not {n}");
        captured.extend(drv.captured.borrow().iter().copied());
        forget_calls(&drv);
        if slot(&r, key).parts_dirty == 0 {
            break;
        }
    }
    let st = slot(&r, key);
    assert_eq!(st.parts_dirty, 0, "every part was captured again");
    let built = (0..layout.parts()).filter(|&p| st.parts_empty & (1 << p) == 0);
    assert!(built.map(|p| port_scene_part_key(key, p, layout.tiles())).all(|k| captured.contains(&k)));
    set_port_static_scene_driver(None);
}

/// Behaviour: a `PostViewRefresh` with `data1 == 0` (`MSG_NIGHT_CHANGE_DONE`, posted by the lot
/// developer once every building is lit for night or day) marks every retained static slot stale in
/// Classic, Free and Orthographic. One with `data1 != 0` (the camera control's post-view-change
/// message 4, which always carries its zoom pointers) keeps every slot in each of those modes.
/// Why: the Free / Orthographic arm also caught `MSG_NIGHT_CHANGE_DONE`, so the modern cameras
/// kept replaying the daytime city after nightfall, with no night lights.
#[test]
fn night_change_done_marks_retained_scenes_stale_in_every_camera_mode() {
    use framework::message2::{Message2, MessageRef, StandardMessage};
    framework::clock::set_deterministic(false);
    for mode in [CameraMode::Classic, CameraMode::Free, CameraMode::Orthographic] {
        let r = renderer_with_classic_view(1);
        set_mode(&r, mode);
        let (a, b) = (port_static_slot_key(mode, 1, 0), port_static_slot_key(mode, 4, 2));
        let capture_all = || {
            for k in [a, b] {
                r.port_static_slots
                    .borrow_mut()
                    .insert(k, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
            }
            r.full_view_update.set(false);
        };
        let stale = |r: &Render3D| [a, b].map(|k| slot(r, k).dirty);
        let refresh = |data1: u64| {
            let m = StandardMessage::new();
            m.set_type(<msg::PostViewRefresh as MessageId>::ID);
            m.set_data(1, data1);
            let m: MessageRef = m;
            assert!(r.do_message_impl(&m), "{mode:?}: handled");
        };

        capture_all();
        refresh(0x1000);
        assert!(r.full_view_update.get(), "{mode:?}: a camera update still redraws");
        assert_eq!(stale(&r), [false, false], "{mode:?}: a camera update keeps every slot");

        capture_all();
        refresh(0);
        assert!(r.full_view_update.get(), "{mode:?}: MSG_NIGHT_CHANGE_DONE redraws");
        assert_eq!(stale(&r), [true, true], "{mode:?}: MSG_NIGHT_CHANGE_DONE marks every slot stale");
    }
}

/// Behaviour: a Classic capture region is the frustum's ground rectangle grown by
/// `port_classic_capture_pad(zoom)` (128 m for zooms 0..=2, 384 m for zoom 3, 256 m for zoom 4)
/// and cut to the city; zoomed out (zoom <= 2) on a city of at most 2048 m it is the whole city;
/// unknown city: the rectangle itself.
/// Why: wider margins at zooms 3 and 4 prevent normal panning from missing the VRAM slot and let
/// zoom-out proxy replays cover the full adjacent viewport while staying well under VRAM limits.
#[test]
fn classic_capture_region_pads_and_takes_small_cities_whole() {
    assert_eq!(port_classic_capture_pad(0), PORT_CLASSIC_CAPTURE_PAD);
    assert_eq!(port_classic_capture_pad(2), PORT_CLASSIC_CAPTURE_PAD);
    assert_eq!(port_classic_capture_pad(3), PORT_CLASSIC_CAPTURE_PAD_Z3);
    assert_eq!(port_classic_capture_pad(4), PORT_CLASSIC_CAPTURE_PAD_Z4);
    // The pads are constants: the test pins their minimum values.
    #[allow(clippy::assertions_on_constants)]
    {
        assert!(PORT_CLASSIC_CAPTURE_PAD_Z3 >= 384.0 && PORT_CLASSIC_CAPTURE_PAD_Z4 >= 256.0);
    }

    let needed = [500.0, 600.0, 900.0, 1000.0];
    assert_eq!(port_classic_capture_region(&needed, [0.0, 0.0], 3), needed, "city unknown");
    let big = [4096.0, 4096.0];
    assert_eq!(port_classic_capture_region(&needed, big, 4), [244.0, 344.0, 1156.0, 1256.0], "z=4 +256m");
    assert_eq!(port_classic_capture_region(&needed, big, 3), [116.0, 216.0, 1284.0, 1384.0], "z=3 +384m");
    assert_eq!(port_classic_capture_region(&[0.0, 0.0, 100.0, 100.0], big, 3), [0.0, 0.0, 484.0, 484.0], "cut");
    let small = [1024.0, 1024.0];
    // Padded: [22, 22, 928, 928], 78% of the city.
    let wide = [150.0, 150.0, 800.0, 800.0];
    assert_eq!(port_classic_capture_region(&wide, small, 2), [0.0, 0.0, 1024.0, 1024.0], "zoomed out: whole city");
    assert_eq!(port_classic_capture_region(&wide, [4096.0, 1024.0], 2), [22.0, 22.0, 928.0, 928.0], "large city");
    assert_eq!(port_classic_capture_region(&needed, small, 1), [0.0, 0.0, 1024.0, 1024.0], "a corner: whole city");
    assert_eq!(port_classic_capture_region(&needed, small, 3), [116.0, 216.0, 1024.0, 1024.0], "zoom 3: padded");
    for z in 0..5 {
        for n in [needed, wide] {
            assert!(port_region_contains(&port_classic_capture_region(&n, small, z), &n), "zoom {z}");
        }
    }
}

/// Behaviour: zoomed out (zoom <= 2) on a city of at most 2048 m, a Classic capture takes the
/// whole city even when the view sees only a corner of it, and a view panned anywhere afterwards
/// is still covered by that slot.
/// Why: measured live (Big City Tutorial, `zoom-ready` frame-log line), a zoom 2 slot captured
/// over the padded view (968 x 2048 m) stopped covering the view after one pan, so the next zoom
/// back to 2 replayed a lower-detail neighbour as a proxy for ~180 ms and then stalled 68 ms on a
/// new capture, instead of replaying the resident slot on its first frame.
#[test]
fn zoomed_out_capture_takes_a_small_city_whole_so_a_pan_keeps_the_slot() {
    let city = [2048.0, 2048.0];
    let corner = [100.0, 100.0, 700.0, 900.0];
    for z in 0..=2 {
        let slot = port_classic_capture_region(&corner, city, z);
        assert_eq!(slot, [0.0, 0.0, 2048.0, 2048.0], "zoom {z}");
        let panned = [1300.0, 1000.0, 1900.0, 1800.0];
        assert!(port_region_contains(&slot, &panned), "zoom {z}: the panned view is still resident");
    }
    assert_ne!(port_classic_capture_region(&corner, city, 3), [0.0, 0.0, 2048.0, 2048.0], "zoom 3 stays padded");
    assert_ne!(port_classic_capture_region(&corner, [4096.0, 4096.0], 2), [0.0, 0.0, 4096.0, 4096.0], "large city");
}

/// Behaviour: `port_find_proxy_zoom_scene_for` picks a clean, resident neighbour slot with the
/// same camera mode and rotation (never the target slot itself): full coverage beats partial
/// overlap, nearer `|z_other - z_new|` beats farther, higher detail (`z_other > z_new`) breaks
/// ties; dirty, refused, evicted, other-rotation, other-mode, non-overlapping slots and
/// deterministic runs return `None`.
/// Why: uncached zooms and pan misses must replay an existing VRAM slot on Frame 0 instead of
/// blocking on a 250+ ms dry cut and capture.
#[test]
fn proxy_zoom_scene_selects_nearest_covering_neighbor_preferring_higher_detail() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let insert = |k: u64, region: [f32; 4]| {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured(region, true));
        drv.slots.borrow_mut().insert(k);
    };
    let needed = [400.0, 400.0, 600.0, 600.0];
    let covers = [200.0, 200.0, 800.0, 800.0];
    let overlaps = [500.0, 500.0, 700.0, 700.0];
    let disjoint = [0.0, 0.0, 100.0, 100.0];

    // Nothing resident yet.
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None);

    // Other rotation and other camera mode are never chosen.
    insert(classic(1, 1), covers);
    insert(port_static_slot_key(CameraMode::Free, 1, 0), covers);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None, "rotation and mode must match");

    // Non-overlapping slot is ignored; overlapping slot is chosen when nothing covers.
    insert(classic(1, 0), disjoint);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None, "disjoint ignored");
    insert(classic(3, 0), overlaps);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(3, 0)), "overlap fallback");

    // Full coverage strictly beats partial overlap, even from a farther zoom.
    insert(classic(0, 0), covers);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(0, 0)), "full coverage wins");

    // Nearer full-coverage slot beats farther full-coverage slot.
    insert(classic(1, 0), covers);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(1, 0)), "nearest wins");

    // On distance tie (|1-2| == |3-2|), higher detail (z=3 > z=1) wins.
    insert(classic(3, 0), covers);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(3, 0)), "higher detail breaks ties");

    // Minor-dirty neighbour is still eligible; major-dirty, capture_failed, and evicted are not.
    r.port_static_slots.borrow_mut().get_mut(&classic(3, 0)).unwrap().minor_dirty = true;
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(3, 0)), "minor_dirty ok");
    r.port_static_slots.borrow_mut().get_mut(&classic(3, 0)).unwrap().dirty = true;
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(1, 0)), "dirty skipped");
    r.port_static_slots.borrow_mut().get_mut(&classic(1, 0)).unwrap().capture_failed = true;
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(classic(0, 0)), "capture_failed skipped");
    drv.slots.borrow_mut().remove(&classic(0, 0));
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None, "evicted from driver skipped");

    // Target slot itself is never returned as its own proxy.
    insert(classic(2, 0), covers);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None, "never self-proxy");

    // Deterministic runs always return None.
    insert(classic(3, 0), covers);
    framework::clock::set_deterministic(true);
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), None, "deterministic: no proxy");
    framework::clock::set_deterministic(false);
    set_port_static_scene_driver(None);
}

/// Behaviour: an active proxy zoom swap (`port_begin_proxy_zoom_swap`) suppresses dirty rectangles
/// and `TerrainRedisplayed` even when the target slot has never been captured yet; ending it
/// (`port_end_proxy_zoom_swap`) clears the proxy, keeps the neighbour slot clean, starts the
/// terrain grace window, and schedules a full view update for native capture; leaving the view
/// cancels the proxy swap.
/// Why: Frame 0..N replay the neighbour slot while background ticks swap occupants without partial
/// redraw storms, then seamlessly capture the crisp native slot.
#[test]
fn proxy_zoom_swap_suppresses_dirty_rects_and_triggers_capture_on_end() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_grid();
    *r.options.borrow_mut() = Some(Rc::new(TestOptions) as Rc<dyn RenderOptions>);
    let proxy = classic(2, 0);
    let target = classic(3, 0);
    r.port_static_slots.borrow_mut().insert(proxy, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    r.full_view_update.set(false);
    r.backing_store_valid.set(true);

    // Target slot does not exist in `port_static_slots` yet (first visit to z=3).
    assert!(r.port_static_slot(target).is_none());
    r.port_begin_proxy_zoom_swap(3, 0, proxy);
    assert_eq!(r.st.rd(|s| s.port_proxy_swap), Some(PortProxySwap { target_key: target, proxy_key: proxy }));
    assert!(r.port_any_swap_pending(), "proxy swap counts as active swap");
    assert!(r.port_terrain_redisplay_suppressed(), "TerrainRedisplayed suppressed during proxy swap");
    assert!(r.port_swap_pending(Some(target)), "target swaps suppressed even without slot entry");

    // Queued model changes inside the target swap scope must not dirty the proxy or queue rects.
    let m = model_at(20.0, 20.0);
    let ge = add_to_grid(&r, &m, 4);
    {
        let _swap = r.port_zoom_model_swap(3, 0);
        r.queue_model_change(&ge, &m, 0, ge.bounds.get());
    }
    r.process_model_change_queue();
    assert!(!slot(&r, proxy).dirty && !slot(&r, proxy).minor_dirty, "proxy slot stays clean");
    assert_eq!(r.st.rd(|s| s.port_swap_stats).dirty_rects, 0, "no dirty rects queued during proxy swap");

    // Ending the proxy swap clears it, keeps the proxy clean, sets grace and schedules full redraw.
    r.port_end_proxy_zoom_swap(3, 0);
    assert_eq!(r.st.rd(|s| s.port_proxy_swap), None);
    assert!(!r.port_any_swap_pending());
    assert!(r.port_terrain_redisplay_suppressed(), "grace draws after proxy swap");
    assert!(r.full_view_update.get() && !r.backing_store_valid.get(), "schedules native capture");
    assert!(!slot(&r, proxy).dirty && !slot(&r, proxy).minor_dirty, "proxy slot preserved");

    // Zooming away cancels an in-flight proxy swap.
    r.port_begin_proxy_zoom_swap(3, 0, proxy);
    r.do_view_zoom_change3(3, 0, 4, 0);
    assert_eq!(r.st.rd(|s| s.port_proxy_swap), None, "view change cancels old proxy swap");

    // Deterministic mode never suppresses terrain redisplay even if set.
    r.port_begin_proxy_zoom_swap(4, 0, proxy);
    framework::clock::set_deterministic(true);
    assert!(!r.port_any_swap_pending() && !r.port_terrain_redisplay_suppressed());
    framework::clock::set_deterministic(false);
}

/// Behaviour: during an active proxy swap, `port_draw_static` replays the neighbour proxy slot
/// instead of capturing the half-swapped grid; once `port_end_proxy_zoom_swap` completes, the next
/// `port_draw_static` captures the native target slot into VRAM.
/// Why: Frame 0 of an uncached zoom must render via GPU replay (~5 ms), then upgrade seamlessly
/// to the crisp native slot once visible occupants finish swapping.
#[test]
fn port_draw_static_replays_proxy_during_swap_and_captures_native_after() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let mut cam = ::av_scene3d::camera::Camera::new();
    cam.init();
    cam.set_viewport(1280.0, 720.0);
    cam.set_ortho(-400.0, 400.0, -300.0, 300.0, 10.0, 9000.0);
    cam.set_position([1500.0, 1400.0, 1500.0]);
    cam.look_at([500.0, 0.0, 500.0], [0.0, 1.0, 0.0]);
    let cam_rc = Rc::new(RefCell::new(cam));
    *r.camera.borrow_mut() = Some(camera_from_any(&cam_rc));
    r.st.borrow_mut().city_size = [2048.0, 2048.0];
    {
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut v = cell.borrow_mut();
        v.city_width = 2048.0;
        v.city_depth = 2048.0;
        v.viewport_width = 1280;
        v.viewport_height = 720;
        // Frustum corners projecting onto ground [300, 300]..[700, 700].
        v.view_corners[0] = [300.0, 100.0, 300.0];
        v.view_corners[3] = [700.0, 100.0, 300.0];
        v.view_corners[4] = [300.0, 0.0, 700.0];
        v.view_corners[7] = [700.0, 0.0, 700.0];
    }
    assert!(r.port_static_needed_region().is_some(), "valid classic frustum");
    let dc = r.dc();
    dc.set_zoom_and_rotation_fields(3, 0);

    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let proxy = classic(2, 0);
    let target = classic(3, 0);
    r.port_static_slots.borrow_mut().insert(proxy, PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true));
    drv.slots.borrow_mut().insert(proxy);

    // Frame 0 during proxy swap: replays proxy, does NOT capture target.
    r.port_begin_proxy_zoom_swap(3, 0, proxy);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![proxy], "replayed proxy on Frame 0");
    assert!(drv.captured.borrow().is_empty(), "did not capture half-swapped grid");
    assert!(r.port_static_slot(target).is_none());

    // After swap ends: captures native target slot into VRAM.
    r.port_end_proxy_zoom_swap(3, 0);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![target], "captured crisp native target slot");
    assert!(r.port_static_slot(target).is_some(), "target slot now resident");
    set_port_static_scene_driver(None);
}

/// Behaviour: a slot marked stale while its resident zoom swap is still pending is drawn from the
/// grid and never captured; it stays stale with its swap pending (so terrain redisplays stay
/// suppressed), and the swap's end schedules one full view update whose draw captures it once.
/// Why: the guard against capturing a half-swapped grid only covered clean slots; a dirty slot was
/// captured with models missing or at the wrong zoom, and the capture cleared `swap_pending` while
/// the background loader was still swapping (models popped in late, spiral partial redraws came back).
#[test]
fn a_stale_slot_is_never_captured_while_its_zoom_swap_is_pending() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let key = classic(1, 0);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![key], "the first draw captures the slot");
    forget_calls(&drv);

    r.port_begin_zoom_swap(1, 0);
    r.port_mark_static_dirty();
    r.port_draw_static(&*dc);
    assert!(drv.captured.borrow().is_empty(), "never captured from the half-swapped grid");
    let st = slot(&r, key);
    assert!(st.swap_pending && st.dirty, "still stale and pending: {st:?}");
    assert!(r.port_any_swap_pending(), "terrain redisplays stay suppressed");
    r.port_draw_static(&*dc);
    assert!(drv.captured.borrow().is_empty(), "nor on the next draws of the swap");

    r.full_view_update.set(false);
    r.port_end_zoom_swap(1, 0);
    assert!(r.full_view_update.get(), "the swap's end schedules the capture");
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![key], "captured once, after the swap");
    let st = slot(&r, key);
    assert!(!st.swap_pending && !st.dirty && !st.capture_failed);

    // A clean resident slot's swap ending schedules nothing: its replay is still right.
    r.port_begin_zoom_swap(1, 0);
    r.full_view_update.set(false);
    r.port_end_zoom_swap(1, 0);
    assert!(!r.full_view_update.get(), "a clean slot needs no redraw");
    set_port_static_scene_driver(None);
}

/// [`renderer_with_classic_view`] over a 16384 x 12288 m giant city, with a quad grid.
fn renderer_with_giant_classic_view(zoom: i32) -> Rc<Render3D> {
    let r = renderer_with_classic_view(zoom);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.st.borrow_mut().city_size = [16384.0, 12288.0];
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    cell.borrow_mut().city_width = 16384.0;
    cell.borrow_mut().city_depth = 12288.0;
    r
}

/// Behaviour: a slot whose last capture was refused (past the VRAM cap) over a wide region is
/// captured again once the view needs a region at most half as large; a refused capture of a view
/// that keeps its size is not tried again every draw.
/// Why: `capture_failed` stayed set however small the view became, so one look at the horizon (or
/// one overview level) drew that slot from the grid every frame until some unrelated major change.
#[test]
fn a_refused_slot_is_captured_again_once_the_view_narrows() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_giant_classic_view(1);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let key = classic(1, 0);
    let whole = [0.0, 0.0, 16384.0, 12288.0];
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured_drawn(whole, whole, false));

    // The 400 m view is far narrower than the refused whole city: tried again, refused again.
    drv.decline.borrow_mut().insert(key, 1);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![key], "the narrowed view is captured again");
    let st = slot(&r, key);
    assert!(st.capture_failed && port_region_contains(&st.region, &r.port_static_needed_region().unwrap()));
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![key], "the same view refused: not tried every draw");

    // Accepted this time: resident, and the next draw replays it.
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured_drawn(whole, whole, false));
    forget_calls(&drv);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![key]);
    assert!(!slot(&r, key).capture_failed && drv.slots.borrow().contains(&key), "resident");
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![key], "a narrow view replays on the next draw");
    set_port_static_scene_driver(None);
}

/// Behaviour: the giant-city overview levels (-1, -2: zoom 1 drawn at magnification 1/2 and 1/4)
/// each have their own retained slot, apart from zoom 1's and from each other; a capture refused
/// at overview -2 leaves zoom 1's resident scene clean and replayed.
/// Why: the overview levels are integer zoom 0 with a magnification, so they shared zoom 1's slot
/// key, and an over-cap capture at overview -2 also disabled zoom 1's replays.
#[test]
fn overview_levels_have_their_own_slots() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_giant_classic_view(0);
    let cc = crate::camera_control::CameraControlImpl::new();
    cc.min_zoom.set(-2.0);
    *r.camera_control.borrow_mut() = Some(cc.clone() as Rc<dyn RenderCameraControl>);
    let dc = r.dc();
    let zoom1 = classic(0, 0);
    let mut keys = Vec::new();
    for mag in [1.0, 0.5, 0.25] {
        cc.custom_magnification.set(mag);
        keys.push(r.port_static_slot_key_now());
    }
    assert_eq!(keys[0], zoom1, "zoom 1 keeps its key");
    let unique: std::collections::HashSet<u64> = keys.iter().copied().collect();
    assert_eq!(unique.len(), 3, "zoom 1, overview -1 and overview -2 apart: {keys:#x?}");
    for &k in &keys[1..] {
        assert!(k >> 24 == 0 && k >> 16 == 0, "{k:#x} is a Classic logical slot");
        assert!(!graphic::wgpu_driver::render::retained::is_region_tile_slot(k));
    }

    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    cc.custom_magnification.set(1.0);
    r.port_draw_static(&*dc);
    assert!(drv.slots.borrow().contains(&zoom1), "zoom 1 captured");
    cc.custom_magnification.set(0.25);
    drv.decline.borrow_mut().insert(keys[2], 1);
    r.port_draw_static(&*dc);
    assert!(slot(&r, keys[2]).capture_failed, "overview -2 refused");
    cc.custom_magnification.set(1.0);
    forget_calls(&drv);
    r.port_draw_static(&*dc);
    assert!(!slot(&r, zoom1).capture_failed, "zoom 1 untouched");
    assert_eq!(*drv.replayed.borrow(), vec![zoom1], "zoom 1 still replays");
    set_port_static_scene_driver(None);
}

/// A renderer with a Classic orthographic camera over a 2048 m city whose frustum's ground
/// rectangle is [300, 300]..[700, 700], at zoom `zoom`, rotation 0.
fn renderer_with_classic_view(zoom: i32) -> Rc<Render3D> {
    let r = Render3D::new();
    *r.options.borrow_mut() = Some(Rc::new(TestOptions) as Rc<dyn RenderOptions>);
    let mut cam = ::av_scene3d::camera::Camera::new();
    cam.init();
    cam.set_viewport(1280.0, 720.0);
    cam.set_ortho(-400.0, 400.0, -300.0, 300.0, 10.0, 9000.0);
    cam.set_position([1500.0, 1400.0, 1500.0]);
    cam.look_at([500.0, 0.0, 500.0], [0.0, 1.0, 0.0]);
    *r.camera.borrow_mut() = Some(camera_from_any(&Rc::new(RefCell::new(cam))));
    r.st.borrow_mut().city_size = [2048.0, 2048.0];
    {
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut v = cell.borrow_mut();
        v.city_width = 2048.0;
        v.city_depth = 2048.0;
        v.viewport_width = 1280;
        v.viewport_height = 720;
        v.view_corners[0] = [300.0, 100.0, 300.0];
        v.view_corners[3] = [700.0, 100.0, 300.0];
        v.view_corners[4] = [300.0, 0.0, 700.0];
        v.view_corners[7] = [700.0, 0.0, 700.0];
    }
    r.dc().set_zoom_and_rotation_fields(zoom, 0);
    r
}

/// Behaviour: the city-load prebuild (`port_prebuild_zoom_scenes_with`) visits every zoom 0..=4
/// of the current rotation, the starting zoom last, and captures each offscreen (nothing drawn
/// into the target) over the region its loaded models cover; it ends at the starting zoom. After
/// it, a zoom change finds the target zoom's own slot resident and its very first draw replays
/// it: no proxy frame, no capture stall.
/// Why: the first visit to a zoom used to replay a neighbour zoom as a proxy for 140-250 ms and
/// then stall 66-94 ms on a capture; building every zoom's scene while the city loads moves that
/// cost into the loading screen.
#[test]
fn city_load_prebuild_makes_every_zoom_resident_and_the_first_draw_replays_it() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let mut visited = Vec::new();
    let mut loaded = Vec::new();
    let built = r.port_prebuild_zoom_scenes_with(
        |z| {
            visited.push(z);
            dc.set_zoom_and_rotation_fields(z, 0);
        },
        |z| {
            loaded.push(z);
            Some([0.0, 0.0, 2048.0, 2048.0])
        },
    );
    assert_eq!(built, vec![0, 2, 3, 4, 1], "every zoom, the starting one last");
    assert_eq!(visited, vec![0, 2, 3, 4, 1], "the camera returns to the starting zoom at the end");
    assert_eq!(loaded, built, "each zoom's models load before its capture");
    assert_eq!(dc.zoom(), 1, "back at the starting zoom");
    assert!(r.port_whole_city_scene_resident(1, 0), "a pan inside the whole-city scene needs no model load");
    assert!(!r.port_whole_city_scene_resident(1, 1), "no scene for another rotation");
    let needed = r.port_static_needed_region().unwrap();
    for z in 0..=4 {
        let key = classic(z, 0);
        assert!(drv.slots.borrow().contains(&key), "zoom {z} resident");
        assert!(drv.offscreen.borrow().iter().any(|&(k, _)| k == key), "zoom {z} captured offscreen");
        let st = slot(&r, key);
        assert!(!st.dirty && !st.minor_dirty && !st.capture_failed, "zoom {z} clean");
        assert!(port_region_contains(&st.region, &needed), "zoom {z} covers the view");
        assert!(r.port_has_cached_zoom_scene(z, 0), "zoom {z}: the loader skips its commit");
    }
    let total: u64 = drv.offscreen.borrow().iter().map(|&(_, cap)| cap).max().unwrap();
    assert!(total <= PORT_PREBUILD_BUDGET_BYTES, "no capture may exceed the prebuild budget");

    // First visit of zoom 4 after loading: its own slot on the first draw.
    drv.captured.borrow_mut().clear();
    r.do_view_zoom_change3(1, 0, 4, 0);
    assert_eq!(r.port_find_proxy_zoom_scene(4, 0).map(|_| ()), Some(()), "neighbours resident too");
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![classic(4, 0)], "the target slot itself");
    assert!(drv.captured.borrow().is_empty(), "no capture stall");
    set_port_static_scene_driver(None);
}

/// Behaviour: the prebuild leaves no pending pixel move of the camera behind.
/// Why: each zoom it visits moves the camera, which queues a pixel shift of the saved static view
/// for the next draw; the prebuild ends on the camera it started with, so the first real frame
/// must not shift the saved view (it showed a displaced strip of the city's edge at zoom 0).
#[test]
fn prebuild_leaves_no_pending_camera_pixel_move() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(0);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv as Rc<dyn PortStaticSceneDriver>));
    r.port_prebuild_zoom_scenes_with(
        |z| {
            dc.set_zoom_and_rotation_fields(z, 0);
            r.st.borrow_mut().camera_move_x = r.st.rd(|s| s.camera_move_x) + 40;
            r.st.borrow_mut().camera_move_y = r.st.rd(|s| s.camera_move_y) - 95;
        },
        |_| Some([0.0, 0.0, 2048.0, 2048.0]),
    );
    assert_eq!((r.st.rd(|s| s.camera_move_x), r.st.rd(|s| s.camera_move_y)), (0, 0));
    set_port_static_scene_driver(None);
}

/// Behaviour: the prebuild marks the 3D camera as not pushed before it sets up each zoom's frame.
/// Why: the 3D camera is pushed once per frame and skipped while it stays current; the prebuild
/// sets up one frame per zoom inside a single draw, so without a fresh push every zoom after the
/// first would be captured with the first zoom's view matrix.
#[test]
fn prebuild_pushes_the_camera_again_for_every_zoom() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(0);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv as Rc<dyn PortStaticSceneDriver>));
    let mut stale = Vec::new();
    r.port_prebuild_zoom_scenes_with(
        |z| dc.set_zoom_and_rotation_fields(z, 0),
        |z| {
            if r.st.rd(|s| s.camera_view) == 2 {
                stale.push(z);
            }
            // The frame setup pushes the 3D camera, which makes it the current view.
            r.st.borrow_mut().camera_view = 2;
            Some([0.0, 0.0, 2048.0, 2048.0])
        },
    );
    assert_eq!(stale, Vec::<i32>::new(), "zooms set up with the previous zoom's camera");
    set_port_static_scene_driver(None);
}

/// Behaviour: a prebuild capture over its byte cap is taken again over a narrower region (the
/// view grown by a smaller margin), which still covers the view; deterministic runs never
/// prebuild.
/// Why: a large dense city at zoom 4 does not fit whole in the VRAM budget; the widest region that
/// fits still makes the first visit instant around the starting view.
#[test]
fn prebuild_narrows_an_over_budget_zoom_and_never_runs_deterministic() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(2);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    drv.decline.borrow_mut().insert(classic(4, 0), 1);
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let built = r.port_prebuild_zoom_scenes_with(
        |z| dc.set_zoom_and_rotation_fields(z, 0),
        |_| Some([0.0, 0.0, 2048.0, 2048.0]),
    );
    assert_eq!(built, vec![0, 1, 3, 4, 2]);
    let z4 = slot(&r, classic(4, 0));
    let needed = r.port_static_needed_region().unwrap();
    assert!(port_region_contains(&z4.region, &needed), "still covers the view");
    assert!(!port_region_contains(&z4.region, &[0.0, 0.0, 2048.0, 2048.0]), "narrower than the city");
    assert_eq!(drv.offscreen.borrow().iter().filter(|&&(k, _)| k == classic(4, 0)).count(), 2, "taken twice");

    framework::clock::set_deterministic(true);
    let r = renderer_with_classic_view(2);
    let dc = r.dc();
    let built = r.port_prebuild_zoom_scenes_with(|z| dc.set_zoom_and_rotation_fields(z, 0), |_| None);
    assert!(built.is_empty(), "deterministic: nothing");
    framework::clock::set_deterministic(false);
    set_port_static_scene_driver(None);
}

/// Behaviour: every capture of a retained scene, at city load (the prebuild) and in play, first
/// tells the driver the camera's own projection.
/// Why: the game lifts terrain shadows and lot decals off the ground with a depth offset in the
/// projection it loads for those draws. The driver keeps each captured draw's difference from the
/// camera projection; without it a replayed scene drew them at the ground's own depth, where they
/// fail the depth test, so a city shown from its prebuilt scene had no shadows until a zoom
/// captured the view again.
#[test]
fn every_capture_tells_the_driver_the_camera_projection() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let camera = r.port_camera_view_and_proj().map(|(_, p)| port_columns(&p));
    assert!(camera.is_some());
    r.port_draw_static(&*dc);
    assert_eq!(*drv.captured.borrow(), vec![classic(1, 0)], "the first draw captures");
    assert_eq!(*drv.capture_projections.borrow(), vec![camera], "an in-play capture");

    drv.capture_projections.borrow_mut().clear();
    let built = r.port_prebuild_zoom_scenes_with(
        |z| dc.set_zoom_and_rotation_fields(z, 0),
        |_| Some([0.0, 0.0, 2048.0, 2048.0]),
    );
    assert_eq!(built.len(), 5);
    assert_eq!(*drv.capture_projections.borrow(), vec![camera; 5], "every prebuilt zoom");
    set_port_static_scene_driver(None);
}

/// Behaviour: the terrain redisplays the city-load prebuild caused are not city edits. They are
/// dropped for `PORT_SWAP_TERRAIN_GRACE_DRAWS` draws after it, every prebuilt scene stays clean,
/// and the first zoom to one of them replays it without a refresh capture once settled. A terrain
/// redisplay after that window is a city edit again.
/// Why: loading each zoom's models redisplays the terrain under every one of them (hundreds of
/// thousands of posted messages, delivered after the prebuild). They marked every fresh scene as
/// edited, so the first zoom after loading a city stalled 120-290 ms on a capture of a scene that
/// was already up to date.
#[test]
fn the_prebuilds_terrain_redisplays_are_not_city_edits() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.st.borrow_mut().viewport_width = 1280;
    r.st.borrow_mut().viewport_height = 720;
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    r.port_prebuild_zoom_scenes_with(|z| dc.set_zoom_and_rotation_fields(z, 0), |_| Some([0.0, 0.0, 2048.0, 2048.0]));
    assert!(r.port_terrain_redisplay_suppressed(), "the prebuild's posted redisplays are dropped");
    assert_eq!(r.st.rd(|s| s.port_swap_grace), PORT_SWAP_TERRAIN_GRACE_DRAWS);
    for z in 0..=4 {
        let st = slot(&r, classic(z, 0));
        assert!(!st.edit_dirty && !st.minor_dirty && !st.dirty, "zoom {z} is up to date");
    }

    // The first zoom after loading: replayed, and nothing to refresh once settled.
    r.st.borrow_mut().port_swap_grace = 0;
    r.st.borrow_mut().port_swap_grace_window = None;
    drv.captured.borrow_mut().clear();
    r.port_begin_zoom_swap(2, 0);
    r.do_view_zoom_change3(1, 0, 2, 0);
    r.port_draw_static(&*dc);
    r.full_view_update.set(false);
    r.backing_store_valid.set(true);
    r.port_end_zoom_swap(2, 0);
    r.st.borrow_mut().port_swap_grace = 0;
    r.st.borrow_mut().port_swap_grace_window = None;
    assert_eq!(*drv.replayed.borrow(), vec![classic(2, 0)]);
    assert!(!r.port_refresh_replayed_edit(), "no refresh capture of an up to date scene");
    assert!(drv.captured.borrow().is_empty());

    // A real edit afterwards still marks the scenes.
    assert!(!r.port_terrain_redisplay_suppressed());
    r.full_view_update.set(true);
    r.port_terrain_dirty_rectangle([100, 100, 160, 140], 0);
    r.full_view_update.set(false);
    assert!(slot(&r, classic(2, 0)).edit_dirty, "a tree planted later is an edit");
    set_port_static_scene_driver(None);
}

/// A [`renderer_with_classic_view`] at zoom 1 with a quad grid, a driver holding the resident
/// scenes of zooms 1 and 2 over the whole city, both captured long enough ago to be past the
/// minor-change cooldown, and the frame already drawn (no full view update pending).
fn renderer_with_two_resident_zooms() -> (Rc<Render3D>, Rc<TestDriver>) {
    let r = renderer_with_classic_view(1);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.st.borrow_mut().viewport_width = 1280;
    r.st.borrow_mut().viewport_height = 720;
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let long_ago = std::time::Instant::now().checked_sub(PORT_STATIC_MINOR_COOLDOWN * 2).unwrap();
    for z in [1, 2] {
        let mut st = PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true);
        st.last_minor_capture = Some(long_ago);
        r.port_static_slots.borrow_mut().insert(classic(z, 0), st);
        drv.slots.borrow_mut().insert(classic(z, 0));
    }
    (r, drv)
}

/// The zoom 1 -> 2 change of [`renderer_with_two_resident_zooms`] as live play does it: the
/// resident scene of zoom 2 is replayed on the zoom's first frame while the grid catches up in
/// the background, then the swap ends and the frame is on screen.
fn zoom_to_resident_two(r: &Render3D, drv: &TestDriver) {
    let dc = r.dc();
    r.port_begin_zoom_swap(2, 0);
    r.do_view_zoom_change3(1, 0, 2, 0);
    let hidden = r.port_static_slot(classic(2, 0)).is_some_and(|st| r.port_edits_hidden(&st));
    r.port_draw_static(&*dc);
    // Unless it hides city edits no overlay can show: the city is then drawn from the grid.
    let want = if hidden { vec![] } else { vec![classic(2, 0)] };
    assert_eq!(*drv.replayed.borrow(), want, "the zoom's first frame replays its scene");
    assert!(drv.captured.borrow().is_empty(), "no capture on the zoom frame");
    r.full_view_update.set(false);
    r.backing_store_valid.set(true);
    assert!(!r.port_refresh_replayed_edit(), "never refreshed from the half-swapped grid");
    r.port_end_zoom_swap(2, 0);
}

/// The view utilities of [`renderer_with_two_resident_zooms`] looking straight along z with one
/// viewport pixel per world unit, so a world box at (x, y) projects near pixel (x, 300 - y).
fn project_one_pixel_per_unit(r: &Render3D) {
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    let mut v = cell.borrow_mut();
    (v.camera_x, v.camera_y, v.camera_z) = (0.0, 0.0, 0.0);
    (v.cos_yaw, v.sin_yaw, v.cos_pitch, v.sin_pitch) = (1.0, 0.0, 1.0, 0.0);
    (v.view_left, v.view_top) = (0.0, 300.0);
    (v.view_to_viewport_scale_x, v.view_to_viewport_scale_y) = (1.0, 1.0);
}

/// Behaviour: a small city edit (one static model inserted outside any zoom swap, far below the
/// major threshold) made at zoom 1 marks every resident scene as edited and each remembers where
/// the edit is. Zooming to zoom 2 still replays its resident scene on the first frame, but once
/// the background swap has ended and the camera stands still, the edit's rectangle on screen is
/// queued as a dirty rectangle (the original's partial view update then draws the city as it is
/// there). No full view update, no capture; once per replay, not every frame.
/// Why: a road placed right before a zoom vanished, because the zoom replayed the scene captured
/// before the road and nothing redrew the standing view until the player moved the camera.
/// Capturing the whole view again for it stalled the settled view 120-290 ms, and in a running
/// city the simulation edits something before nearly every zoom.
#[test]
fn a_small_city_edit_is_refreshed_after_zooming_to_a_resident_scene() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let (z1, z2) = (classic(1, 0), classic(2, 0));
    let road = model_at(500.0, 500.0);
    let ge = add_to_grid(&r, &road, 4);
    r.full_view_update.set(true);
    queue(&r, &ge, &road, 0);
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    for k in [z1, z2] {
        let st = slot(&r, k);
        assert!(st.edit_dirty && st.minor_dirty && !st.dirty, "slot {k:#x}: a small edit");
        assert_eq!(st.edits.known().map(<[_]>::len), Some(1), "slot {k:#x} knows where");
    }
    assert!(!r.port_refresh_replayed_edit(), "no stale replay on screen yet: nothing to refresh");

    zoom_to_resident_two(&r, &drv);
    assert!(r.dirty_rectangle_queue.borrow().is_empty());
    assert!(r.port_refresh_replayed_edit(), "the settled view shows the city before the edit");
    let queued: Vec<[i32; 4]> = r.dirty_rectangle_queue.borrow().iter().map(|n| n.rect).collect();
    assert_eq!(queued.len(), 1, "the edit's rectangle is redrawn");
    let [x0, y0, x1, y1] = queued[0];
    assert!(x0 <= 500 && 500 <= x1 && y0 < y1 && y1 <= 720, "around the road: {queued:?}");
    assert!(!r.full_view_update.get() && r.backing_store_valid.get(), "no full redraw");
    assert!(drv.captured.borrow().is_empty(), "no capture");
    assert!(!slot(&r, z1).dirty && !slot(&r, z2).dirty, "no scene is thrown away");
    r.dirty_rectangle_queue.borrow_mut().clear();
    assert!(!r.port_refresh_replayed_edit(), "refreshed once");
    assert!(r.dirty_rectangle_queue.borrow().is_empty());
    assert!(slot(&r, z1).edit_dirty && slot(&r, z2).edit_dirty, "the scenes keep their mark for their next replay");
    set_port_static_scene_driver(None);
}

/// Behaviour: several small city edits on screen behind one replayed scene are redrawn a few per
/// draw ([`PORT_EDIT_PATCH_RECTS_PER_DRAW`]), not all in the draw that finds the view settled.
/// Why: a running city edits a handful of places between two zooms; redrawing all their
/// rectangles in one frame made that frame 40 ms long, a visible hitch in a standing view.
#[test]
fn several_city_edits_are_redrawn_a_few_per_draw() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let edits = PORT_EDIT_PATCH_RECTS_PER_DRAW + 2;
    r.full_view_update.set(true);
    for i in 0..edits {
        let road = model_at(150.0 + 150.0 * i.to_f32_lossy(), 500.0);
        let ge = add_to_grid(&r, &road, 4);
        queue(&r, &ge, &road, 0);
    }
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    assert_eq!(slot(&r, classic(2, 0)).edits.known().map(<[_]>::len), Some(edits));

    zoom_to_resident_two(&r, &drv);
    for left in [2, 0] {
        assert!(r.port_refresh_replayed_edit(), "edits left to redraw");
        assert!(!r.dirty_rectangle_queue.borrow().is_empty(), "this draw's share is queued");
        r.dirty_rectangle_queue.borrow_mut().clear();
        assert_eq!(r.st.borrow().port_edit_patch_pending.len(), left, "the rest waits for the next draw");
    }
    assert!(!r.port_refresh_replayed_edit(), "all redrawn");
    assert!(r.dirty_rectangle_queue.borrow().is_empty());
    assert!(!r.full_view_update.get() && drv.captured.borrow().is_empty(), "no full redraw, no capture");
    set_port_static_scene_driver(None);
}

/// Behaviour: a scene edited at more places than it redraws one by one ([`PORT_EDIT_PATCH_RECTS`]),
/// or by an edit of unknown extent, is refreshed whole: a full view update is scheduled (every scene kept)
/// and the next static draw captures the slot again (a scene this large as its parts,
/// [`PortTileLayout`]), which clears its mark. An edit inside a place already remembered takes no
/// new entry.
/// Why: redrawing dozens of rectangles costs more than one capture, and a prop toggling in place
/// must not use the entries up.
#[test]
fn many_city_edits_are_refreshed_by_one_capture() {
    framework::clock::set_deterministic(false);
    let mut e = PortEditBoxes::default();
    assert_eq!(e.known(), None, "no edit: nothing known");
    e.push(Some([0.0, 0.0, 0.0, 10.0, 5.0, 10.0]));
    e.push(Some([2.0, 0.0, 2.0, 8.0, 5.0, 8.0]));
    assert_eq!(e.known().map(<[_]>::len), Some(1), "inside the first");
    for i in 1..PORT_EDIT_BOX_CAP {
        let x = 100.0 * i.to_f32_lossy();
        e.push(Some([x, 0.0, 0.0, x + 10.0, 5.0, 10.0]));
    }
    assert_eq!(e.known().map(<[_]>::len), Some(PORT_EDIT_BOX_CAP));
    e.push(Some([-50.0, 0.0, 0.0, -40.0, 5.0, 10.0]));
    let boxes = e.known().expect("one too many grows the last box");
    assert_eq!(boxes.len(), PORT_EDIT_BOX_CAP);
    assert!(boxes[PORT_EDIT_BOX_CAP - 1][0] <= -50.0, "the last box covers it");
    let mut u = PortEditBoxes::default();
    u.push(None);
    u.push(Some([0.0, 0.0, 0.0, 10.0, 5.0, 10.0]));
    assert_eq!(u.known(), None, "an edit of unknown extent");

    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let z2 = classic(2, 0);
    {
        let mut slots = r.port_static_slots.borrow_mut();
        let st = slots.get_mut(&z2).unwrap();
        st.edit_dirty = true;
        st.minor_dirty = true;
        st.edits = e;
    }
    zoom_to_resident_two(&r, &drv);
    assert!(r.port_refresh_replayed_edit());
    assert!(r.full_view_update.get() && !r.backing_store_valid.get(), "a full redraw is scheduled");
    assert!(r.dirty_rectangle_queue.borrow().is_empty());
    r.port_draw_static(&*r.dc());
    let layout = slot(&r, z2).tiles.expect("a 2 km scene is split instead of captured whole");
    assert_eq!(*drv.captured.borrow(), part_keys(z2, &layout), "zoom 2 captured again, as parts");
    let st = slot(&r, z2);
    assert!(!st.edit_dirty && !st.minor_dirty && !st.dirty && st.edits.known().is_none(), "zoom 2 is up to date");
    r.full_view_update.set(false);
    assert!(!r.port_refresh_replayed_edit(), "refreshed once");
    set_port_static_scene_driver(None);
}

/// Behaviour: the refresh of an edited scene waits for the camera to stand still and for the
/// minor-change cooldown of the slot's last capture, then happens on a later frame.
/// Why: a capture must never land in the middle of a camera move, nor twice within the cooldown.
#[test]
fn an_edit_refresh_waits_for_a_still_camera_and_the_cooldown() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    let z2 = classic(2, 0);
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edit_dirty = true;
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().minor_dirty = true;
    zoom_to_resident_two(&r, &drv);

    let still = r.st.rd(|s| s.port_last_static_camera);
    let (mut view, proj) = still.unwrap();
    view[12] += 16.0;
    r.st.borrow_mut().port_last_static_camera = Some((view, proj));
    assert!(!r.port_refresh_replayed_edit(), "the camera moved since the replay");
    r.st.borrow_mut().port_last_static_camera = still;

    let long_ago = slot(&r, z2).last_minor_capture;
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().last_minor_capture = Some(std::time::Instant::now());
    assert!(!r.port_refresh_replayed_edit(), "cooling down");
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().last_minor_capture = long_ago;
    assert!(r.port_refresh_replayed_edit(), "still and cooled: refreshed");
    set_port_static_scene_driver(None);
}

/// Behaviour: a redisplayed terrain rectangle (the shadow overlay of a planted tree, a terrain
/// edit) smaller than a quarter of the viewport marks every resident scene as edited; a zoom that
/// replays such a scene refreshes it once settled, exactly as for a model edit (a scene this large
/// is captured again as its parts, [`PortTileLayout`]).
/// Why: tree shadows painted on the terrain stayed missing on the replayed scene until the player
/// moved the camera.
#[test]
fn redisplayed_terrain_is_refreshed_after_zooming_to_a_resident_scene() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    let (z1, z2) = (classic(1, 0), classic(2, 0));
    r.full_view_update.set(true);
    r.port_terrain_dirty_rectangle([100, 100, 160, 140], 0);
    r.full_view_update.set(false);
    for k in [z1, z2] {
        let st = slot(&r, k);
        assert!(st.edit_dirty && st.minor_dirty && !st.dirty, "slot {k:#x}: terrain redisplayed");
    }
    zoom_to_resident_two(&r, &drv);
    assert!(r.port_refresh_replayed_edit(), "the settled view lacks the shadow");
    r.port_draw_static(&*r.dc());
    let layout = slot(&r, z2).tiles.expect("a 2 km scene is split instead of captured whole");
    assert_eq!(*drv.captured.borrow(), part_keys(z2, &layout), "zoom 2 captured again as parts, with the shadow");
    set_port_static_scene_driver(None);
}

/// Behaviour: what is not a city edit never schedules a refresh: the model changes of a zoom swap
/// (even hundreds), the redraw of an animated static prop, and a small dirty rectangle that is
/// not redisplayed terrain leave the scene at most slightly stale; the zoom replays it and the
/// settled view is not captured again. Deterministic runs never refresh.
/// Why: a living city animates props every frame and every zoom swaps thousands of models; a
/// capture after each zoom would stall the settled view (the perf gates allow none there).
#[test]
fn zoom_swaps_and_animated_props_never_schedule_an_edit_refresh() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    let (z1, z2) = (classic(1, 0), classic(2, 0));
    r.full_view_update.set(true);
    // A zoom swap's own inserts, for the slot it builds.
    let m = model_at(500.0, 500.0);
    let ge = add_to_grid(&r, &m, 4);
    {
        let _swap = r.port_zoom_model_swap(2, 0);
        r.port_insert_bypass(&ge, &*m);
    }
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().swap_hits = PORT_STATIC_MAJOR_HITS * 4;
    // An animated static prop redrawn in place.
    let prop = model_at(520.0, 520.0);
    let ge = add_to_grid(&r, &prop, 4 | 8);
    queue(&r, &ge, &prop, 3);
    r.process_model_change_queue();
    // A small dirty rectangle of something else.
    r.add_dirty_rectangle(0, [100, 100, 160, 140], None, 0);
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    for k in [z1, z2] {
        let st = slot(&r, k);
        assert!(st.minor_dirty && !st.edit_dirty && !st.dirty, "slot {k:#x}: slightly stale, not edited");
    }
    zoom_to_resident_two(&r, &drv);
    assert!(!r.port_refresh_replayed_edit(), "nothing to refresh");
    assert!(!r.full_view_update.get() && r.backing_store_valid.get(), "the settled view is left alone");
    assert!(drv.captured.borrow().is_empty(), "no capture at all");

    // Deterministic runs keep the original's redraws only.
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edit_dirty = true;
    r.st.borrow_mut().port_edit_replayed = Some(z2);
    framework::clock::set_deterministic(true);
    assert!(!r.port_refresh_replayed_edit(), "deterministic: never");
    framework::clock::set_deterministic(false);
    set_port_static_scene_driver(None);
}

/// Behaviour: replaying a scene captured before a small city edit while the camera moves also
/// draws the recorded edit region on top of the replay in that same frame.
/// Why: the refresh of a replayed edit waits for the camera to stop plus a cooldown, so a road just
/// placed vanished on every pan or zoom and blinked back half a second later.
#[test]
fn replaying_an_edited_scene_while_moving_draws_the_edit_region() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let z1 = classic(1, 0);
    let road = model_at(500.0, 500.0);
    let ge = add_to_grid(&r, &road, 4);
    r.full_view_update.set(true);
    queue(&r, &ge, &road, 0);
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    assert!(slot(&r, z1).edit_dirty && slot(&r, z1).edits.known().is_some());

    // Within the minor-change cooldown of the last capture the stale scene is still replayed.
    r.port_static_slots.borrow_mut().get_mut(&z1).unwrap().last_minor_capture = Some(std::time::Instant::now());
    let dc = r.dc();
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![z1], "the edited scene is replayed");
    let region = r.st.rd(|s| s.port_edit_overlay_region).expect("the edit region is drawn over the replay");
    assert!(region[0] <= 500.0 && 500.0 <= region[2] && region[1] <= 500.0 && 500.0 <= region[3], "{region:?}");
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    assert!(cell.borrow().port_capture_region.is_none(), "the capture region is restored");
    assert!(drv.captured.borrow().is_empty(), "still no capture");

    // Unknown edit places draw no overlay: the settled refresh handles them.
    r.st.borrow_mut().port_edit_overlay_region = None;
    r.port_static_slots.borrow_mut().get_mut(&z1).unwrap().edits.push(None);
    r.port_draw_static(&*dc);
    assert!(r.st.rd(|s| s.port_edit_overlay_region).is_none());
    set_port_static_scene_driver(None);
}

/// Behaviour: a street of many tiles and the lots zoned along it, drawn at a close zoom, are drawn
/// over the far zoom's resident scene on the zoom's first frame, while the background swap is
/// still pending: the overlay covers every edit, however many there are, as long as they stand
/// close together.
/// Why: a new street and its zones vanished at the far zooms (the scene from before the edit, an
/// empty meadow, was replayed) and came back only once the zoom's swap had ended and the view had
/// settled and been captured again, part after part.
#[test]
fn zooming_out_after_a_long_street_draws_every_edit_over_the_replay() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let z2 = classic(2, 0);
    r.full_view_update.set(true);
    // A 40-tile street, then a row of zoned lots beside it.
    for i in 0..40 {
        let x = 400.0 + 16.0 * i as f32;
        for z in [500.0, 516.0] {
            let piece = model_at(x, z);
            let ge = add_to_grid(&r, &piece, 4);
            queue(&r, &ge, &piece, 0);
        }
    }
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    assert!(slot(&r, z2).edit_dirty, "the far scene predates the street");

    let dc = r.dc();
    r.port_begin_zoom_swap(2, 0);
    r.do_view_zoom_change3(1, 0, 2, 0);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![z2], "the zoom's first frame replays its scene");
    let region = r.st.rd(|s| s.port_edit_overlay_region).expect("the street is drawn over the replay");
    assert!(region[0] <= 400.0 && 1034.0 <= region[2], "every tile of the street: {region:?}");
    assert!(region[1] <= 500.0 && 526.0 <= region[3], "and the lots beside it: {region:?}");

    // Edits spread wider than an overlay draws wait for the settled view's refresh.
    r.st.borrow_mut().port_edit_overlay_region = None;
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edits.push(Some([1900.0, 0.0, 500.0, 1910.0, 10.0, 510.0]));
    r.port_draw_static(&*dc);
    assert!(r.st.rd(|s| s.port_edit_overlay_region).is_none(), "1.5 km apart: no overlay");
    set_port_static_scene_driver(None);
}

/// Behaviour: while the far zoom's scene from before a city edit is split into parts to refresh it
/// (a few parts per still draw), the view is drawn from the city as it is (the grid) instead of
/// replaying that stale scene, when the edits are spread too wide to be drawn over it. Edits that
/// fit in an overlay keep the replay with the overlay drawn over it.
/// Why: in a running city the growth everywhere spreads the edits over the whole map, so after
/// zooming out a street just drawn stayed missing (the old meadow) until the split was done, a
/// second or two later, and came back all at once.
#[test]
fn an_edited_scene_being_split_is_drawn_from_the_grid_not_replayed() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let z2 = classic(2, 0);
    zoom_to_resident_two(&r, &drv);
    let layout = PortTileLayout::new([0.0, 0.0, 2048.0, 2048.0], PORT_TILE_MAX).unwrap();
    let edit_far_apart = |r: &Render3D| {
        let mut slots = r.port_static_slots.borrow_mut();
        let st = slots.get_mut(&z2).unwrap();
        (st.edit_dirty, st.minor_dirty) = (true, true);
        st.edits = PortEditBoxes::default();
        st.edits.push(Some([100.0, 0.0, 100.0, 110.0, 10.0, 110.0]));
        st.edits.push(Some([1900.0, 0.0, 1900.0, 1910.0, 10.0, 1910.0]));
        // A split under way: one part built, the next step not due yet.
        (st.tiles, st.parts_unbuilt) = (Some(layout), layout.all_mask() & !1);
        st.last_minor_capture = Some(std::time::Instant::now());
    };
    edit_far_apart(&r);
    let dc = r.dc();
    forget_calls(&drv);
    r.st.borrow_mut().port_edit_refresh = Some(z2);
    r.port_draw_static(&*dc);
    assert!(drv.replayed.borrow().is_empty(), "the stale scene is not replayed: {:?}", drv.replayed.borrow());
    assert!(r.st.rd(|s| s.port_edit_overlay_region).is_none());
    assert_eq!(slot(&r, z2).parts_unbuilt, layout.all_mask() & !1, "the split goes on");

    // Edits close together: replayed, with the overlay drawn over it.
    edit_far_apart(&r);
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edits = PortEditBoxes::default();
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edits.push(Some([100.0, 0.0, 100.0, 110.0, 10.0, 110.0]));
    forget_calls(&drv);
    r.st.borrow_mut().port_edit_refresh = Some(z2);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![z2]);
    assert!(r.st.rd(|s| s.port_edit_overlay_region).is_some());

    // A split of a scene that is not edited (the swap's own models) replays it as it builds.
    edit_far_apart(&r);
    {
        let mut slots = r.port_static_slots.borrow_mut();
        let st = slots.get_mut(&z2).unwrap();
        (st.edit_dirty, st.edits) = (false, PortEditBoxes::default());
    }
    forget_calls(&drv);
    r.st.borrow_mut().port_edit_refresh = Some(z2);
    r.port_draw_static(&*dc);
    assert_eq!(*drv.replayed.borrow(), vec![z2], "not edited: replayed");
    set_port_static_scene_driver(None);
}

/// Edits far apart (no overlay can show them) on slot `key`: one near each corner of the city.
fn edit_far_apart(r: &Render3D, key: u64) {
    let mut slots = r.port_static_slots.borrow_mut();
    let st = slots.get_mut(&key).unwrap();
    (st.edit_dirty, st.minor_dirty) = (true, true);
    st.edits = PortEditBoxes::default();
    st.edits.push(Some([100.0, 0.0, 100.0, 110.0, 10.0, 110.0]));
    st.edits.push(Some([1900.0, 0.0, 1900.0, 1910.0, 10.0, 1910.0]));
}

/// Behaviour: zooming to a resident scene that predates city edits too spread out to draw over it
/// draws the zoom's first frame from the grid instead of replaying it, without capturing the
/// half-swapped grid; once the swap has ended the settled view refreshes the scene. Edits close
/// together keep the instant replay with their overlay.
/// Why: a street drawn at a close zoom vanished at the far zooms (the old meadow was replayed)
/// for the whole background swap and the refresh after it, a second or more, in a running city
/// whose growth spreads the edits everywhere.
#[test]
fn zooming_to_a_scene_hiding_spread_edits_draws_the_grid() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    let z2 = classic(2, 0);
    edit_far_apart(&r, z2);
    zoom_to_resident_two(&r, &drv);
    assert!(drv.replayed.borrow().is_empty(), "not replayed: {:?}", drv.replayed.borrow());
    let st = slot(&r, z2);
    assert!(st.edit_dirty && !st.dirty, "still the resident scene, to refresh once settled");
    assert!(r.port_refresh_replayed_edit(), "the settled view refreshes it");

    // Past the swap, a camera move replays the scene until the view settles.
    forget_calls(&drv);
    r.st.borrow_mut().port_last_static_camera = Some(([0.0; 16], [0.0; 16]));
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.replayed.borrow(), vec![z2], "moving after the swap: replayed");

    // Close together: replayed with the overlay.
    let (r, drv) = renderer_with_two_resident_zooms();
    project_one_pixel_per_unit(&r);
    edit_far_apart(&r, z2);
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edits = PortEditBoxes::default();
    r.port_static_slots.borrow_mut().get_mut(&z2).unwrap().edits.push(Some([100.0, 0.0, 100.0, 110.0, 10.0, 110.0]));
    zoom_to_resident_two(&r, &drv);
    assert_eq!(*drv.replayed.borrow(), vec![z2]);
    assert!(r.st.rd(|s| s.port_edit_overlay_region).is_some());
    set_port_static_scene_driver(None);
}

/// Behaviour: a split scene's stale parts hiding city edits too spread out to draw over them are
/// drawn from the grid on a zoom's first frames and on a still view; while the camera moves
/// they are replayed.
/// Why: as for a single scene, the edits stayed missing until every stale part was captured
/// again, a few parts at a time.
#[test]
fn stale_parts_hiding_spread_edits_are_drawn_from_the_grid() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let dc = r.dc();
    let parts = part_keys(key, &layout);
    let stale = |r: &Render3D| {
        edit_far_apart(r, key);
        let mut slots = r.port_static_slots.borrow_mut();
        let st = slots.get_mut(&key).unwrap();
        st.parts_dirty = 1 << 1;
        st.swap_pending = true;
    };
    stale(&r);
    r.port_draw_static(&*dc);
    let replayed = drv.batches.borrow().concat();
    assert!(!replayed.contains(&parts[1]), "the stale part is drawn from the grid");
    assert!(replayed.contains(&parts[2]), "the others are replayed");

    // Moving, no swap: replayed as it is.
    stale(&r);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().swap_pending = false;
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().last_minor_capture = Some(std::time::Instant::now());
    forget_calls(&drv);
    r.st.borrow_mut().port_last_static_camera = None;
    r.port_draw_static(&*dc);
    r.st.borrow_mut().port_last_static_camera = Some(([0.0; 16], [0.0; 16]));
    r.port_draw_static(&*dc);
    assert!(drv.batches.borrow().last().unwrap().contains(&parts[1]), "moving: replayed");
    set_port_static_scene_driver(None);
}

/// Behaviour: past [`PORT_EDIT_BOX_CAP`] edits a slot still knows where they are: the region
/// covering them grows to take each new one in. Only an edit of unknown extent forgets them.
/// Why: a long session of road building and zoning at a close zoom made the far zooms' scenes
/// forget where the edits were, and their replays then showed none of them.
#[test]
fn edit_boxes_past_the_cap_still_cover_every_edit() {
    let mut edits = PortEditBoxes::default();
    for i in 0..PORT_EDIT_BOX_CAP + 40 {
        let x = 16.0 * i as f32;
        edits.push(Some([x, 0.0, 0.0, x + 10.0, 10.0, 10.0]));
    }
    let boxes = edits.known().expect("still known past the cap");
    assert_eq!(boxes.len(), PORT_EDIT_BOX_CAP);
    let far = 16.0 * (PORT_EDIT_BOX_CAP + 39) as f32 + 10.0;
    assert!(boxes.iter().any(|b| b[3] >= far), "the last edit is covered");
    edits.push(None);
    assert!(edits.known().is_none(), "an edit of unknown extent");
}

/// Sets the view utilities' pitch, as a zoom change of the camera does before the renderer hears
/// of it.
fn set_pitch(r: &Render3D, pitch: f32) {
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    let mut v = cell.borrow_mut();
    (v.cos_yaw, v.sin_yaw) = (0.923_879_5, 0.382_683_43);
    (v.cos_pitch, v.sin_pitch) = (pitch.cos(), pitch.sin());
}

/// The classic pitches of zoom 1 and zoom 2.
const PITCH_Z1: f32 = 0.610_865_24;
const PITCH_Z2: f32 = 0.698_131_7;

/// [`renderer_with_classic_view`] at zoom 1 with static models inserted across the city, clean
/// resident whole-city scenes at zoom 1 and zoom 2, and a driver holding both.
fn renderer_with_resident_city() -> (Rc<Render3D>, Rc<TestDriver>, Vec<Rc<dyn ModelInstanceInterface>>) {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    r.st.borrow_mut().map_scale_factor = 1;
    r.st.borrow_mut().container_offset_x = FV_TO_CX_BASE;
    r.st.borrow_mut().container_offset_y = FV_TO_CY_BASE;
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    set_pitch(&r, PITCH_Z1);
    r.full_view_update.set(true);
    let models: Vec<_> = (0..40u16).map(|i| model_at(f32::from(i) * 48.0, f32::from(i * 7 % 40) * 48.0)).collect();
    for m in &models {
        assert!(r.insert_model_impl(Some(m)));
    }
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    for key in [classic(1, 0), classic(2, 0)] {
        r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true));
        drv.slots.borrow_mut().insert(key);
    }
    (r, drv, models)
}

/// The quadrant rectangle each model is listed under.
fn placements(models: &[Rc<dyn ModelInstanceInterface>]) -> Vec<[i32; 4]> {
    models
        .iter()
        .map(|m| {
            // SAFETY: the models were inserted, so their custom data is their grid element.
            let ge = GridElement3DData::of_model(m.as_ref()).unwrap();
            [ge.base.x1.get(), ge.base.y1.get(), ge.base.x2.get(), ge.base.y2.get()]
        })
        .collect()
}

/// The quadrant rectangle each model would be listed under when placed for the current view.
fn placements_for_view(r: &Render3D, models: &[Rc<dyn ModelInstanceInterface>], rotation: i32) -> Vec<[i32; 4]> {
    let fresh = Render3D::new();
    fresh.st.borrow_mut().map_scale_factor = 1;
    fresh.st.borrow_mut().container_offset_x = FV_TO_CX_BASE;
    fresh.st.borrow_mut().container_offset_y = FV_TO_CY_BASE;
    *fresh.view_utilities_obj.borrow_mut() = r.view_utilities_obj.borrow().clone();
    *fresh.view_utilities.borrow_mut() = r.view_utilities.borrow().clone();
    let grid = fresh.create_quad_grid();
    models
        .iter()
        .map(|m| {
            let mut b = empty_bounds();
            m.get_world_bounds(&mut b);
            let e = ::av_lib::quad_grid::GridElementBase::default();
            grid.set_grid_rect_for_element(
                &rect_f(fresh.world_to_container_rect(&bbox_min(&b), &bbox_max(&b), rotation)),
                &e,
            );
            [e.x1.get(), e.y1.get(), e.x2.get(), e.y2.get()]
        })
        .collect()
}

/// Behaviour: switching between two resident whole-city scenes replays them without re-placing a
/// single static model in the quad grid.
/// Why: re-placing a mega-city's grid held every zoom change for about 40 ms.
#[test]
fn resident_zoom_switch_does_not_replace_static_models() {
    let (r, drv, models) = renderer_with_resident_city();
    let placed = placements(&models);
    for (old, new, pitch) in [(1, 2, PITCH_Z2), (2, 1, PITCH_Z1), (1, 2, PITCH_Z2)] {
        set_pitch(&r, pitch);
        r.do_view_zoom_change3(old, 0, new, 0);
        r.port_draw_static(&*r.dc());
        assert_eq!(placements(&models), placed, "zoom {old} to {new}");
    }
    assert_ne!(placements_for_view(&r, &models, 0), placed, "the new pitch would move them");
    assert_eq!(*drv.replayed.borrow(), vec![classic(2, 0), classic(1, 0), classic(2, 0)]);
    assert!(drv.captured.borrow().is_empty());
    set_port_static_scene_driver(None);
}

/// Behaviour: panning inside a resident whole-city scene replays it and leaves the grid alone,
/// also for a model inserted after the zoom change, which joins the grid's own placement.
#[test]
fn resident_pan_does_not_replace_static_models() {
    let (r, drv, mut models) = renderer_with_resident_city();
    set_pitch(&r, PITCH_Z2);
    r.do_view_zoom_change3(1, 0, 2, 0);
    let mut placed = placements(&models);
    let late = model_at(1000.0, 1000.0);
    set_pitch(&r, PITCH_Z1);
    placed.extend(placements_for_view(&r, std::slice::from_ref(&late), 0));
    set_pitch(&r, PITCH_Z2);
    assert!(r.insert_model_impl(Some(&late)));
    models.push(late);
    for shift in [0.0, 200.0, 900.0] {
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        for i in [0, 3, 4, 7] {
            cell.borrow_mut().view_corners[i][0] = 300.0 + shift + if i == 3 || i == 7 { 400.0 } else { 0.0 };
        }
        r.port_draw_static(&*r.dc());
        assert_eq!(placements(&models), placed, "pan by {shift}");
    }
    assert_eq!(drv.replayed.borrow().len(), 3);
    set_port_static_scene_driver(None);
}

/// Behaviour: once the resident scene is invalidated by an edit, the CPU static draw first
/// re-places every model for the current view; a rotation change does so at once.
#[test]
fn leaving_the_resident_scene_reconciles_static_models() {
    let (r, drv, models) = renderer_with_resident_city();
    set_pitch(&r, PITCH_Z2);
    r.do_view_zoom_change3(1, 0, 2, 0);
    assert_ne!(placements(&models), placements_for_view(&r, &models, 0));
    r.port_mark_static_dirty();
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![classic(2, 0)], "captured again");
    assert_eq!(placements(&models), placements_for_view(&r, &models, 0), "from re-placed models");

    set_pitch(&r, PITCH_Z1);
    r.do_view_zoom_change3(2, 0, 1, 0);
    r.do_view_rotation_change2(1, 0, 1, 1);
    assert_eq!(placements(&models), placements_for_view(&r, &models, 1));
    set_port_static_scene_driver(None);
}

/// Behaviour: while the grid keeps another zoom's placement, a screen position of the current
/// view, at any altitude, is searched in the quadrants where the grid lists the models there.
/// Why: moving models and picking read the grid on every frame.
#[test]
fn queries_reach_the_models_of_a_grid_placed_for_another_pitch() {
    let (r, _drv, _models) = renderer_with_resident_city();
    for (grid_pitch, view_pitch) in [(PITCH_Z1, PITCH_Z2), (PITCH_Z2, PITCH_Z1), (0.523_598_8, 0.785_398_2)] {
        *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
        set_pitch(&r, grid_pitch);
        assert!(r.insert_model_impl(Some(&model_at(0.0, 0.0))));
        set_pitch(&r, view_pitch);
        let project = |pitch: f32, p: [f32; 3]| {
            set_pitch(&r, pitch);
            let mut q = p;
            r.vu().project_point_to_fixed_view_coordinates(&mut q);
            set_pitch(&r, view_pitch);
            [FV_TO_CX_BASE[0] + q[0], FV_TO_CY_BASE[0] - q[1]]
        };
        for p in [[100.0, 0.0, 100.0], [900.0, 300.0, 1500.0], [2000.0, 600.0, 40.0], [1500.0, -10.0, 1900.0]] {
            let now = project(view_pitch, p);
            let listed = project(grid_pitch, p);
            let q = r.port_grid_query_rect([now[0], now[1], now[0], now[1]]);
            assert!(
                q[0] <= listed[0] && listed[0] <= q[2] && q[1] <= listed[1] && listed[1] <= q[3],
                "{grid_pitch} -> {view_pitch} {p:?}: {listed:?} outside {q:?}"
            );
        }
    }
    set_port_static_scene_driver(None);
}

/// Behaviour: the city-load prebuild keeps every zoom of a dense 4 km city whole.
/// Why: with the zoom 1..3 scenes taking 364 MB, the 219 MB closest zoom was refused, captured
/// narrow, and captured again in play (a 470 ms stall).
#[test]
fn prebuild_budget_holds_every_zoom_of_a_mega_city() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(0);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    for (zoom, mb) in [(0, 59), (1, 95), (2, 122), (3, 149), (4, 219)] {
        drv.sizes.borrow_mut().insert(classic(zoom, 0), mb << 20);
    }
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let built = r.port_prebuild_zoom_scenes_with(
        |z| dc.set_zoom_and_rotation_fields(z, 0),
        |_| Some([0.0, 0.0, 2048.0, 2048.0]),
    );
    assert_eq!(built, vec![1, 2, 3, 4, 0]);
    assert_eq!(drv.offscreen.borrow().len(), 5, "no zoom is taken twice");
    set_port_static_scene_driver(None);
}

/// Behaviour: the city-load prebuild builds no zoom of a giant city (wider or deeper than 256 cells, 4096 m): the
/// camera stays on the starting zoom and nothing is captured, so each zoom is captured on its first visit. A city
/// of exactly 256 x 256 cells is still prebuilt at every zoom.
/// Why: on a converted 1024 x 768 city the prebuild took 16 s of the loading screen, five over-budget captures of
/// zoom 4 alone took 6 s, and a giant city's first opening rebuilds every network and lot right after it, which
/// threw every prebuilt scene away on the first frame.
#[test]
fn prebuild_skips_giant_cities_and_keeps_256_cell_ones() {
    framework::clock::set_deterministic(false);
    for (size, prebuilt) in
        [([4096.0, 4096.0], true), ([4112.0, 4096.0], false), ([4096.0, 4112.0], false), ([16384.0, 12288.0], false)]
    {
        let r = renderer_with_classic_view(1);
        r.st.borrow_mut().city_size = size;
        {
            let cell = r.view_utilities_obj.borrow().clone().unwrap();
            let mut v = cell.borrow_mut();
            v.city_width = size[0];
            v.city_depth = size[1];
        }
        let dc = r.dc();
        let drv = Rc::new(TestDriver::default());
        set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
        let mut visited = Vec::new();
        let built = r.port_prebuild_zoom_scenes_with(
            |z| {
                visited.push(z);
                dc.set_zoom_and_rotation_fields(z, 0);
            },
            |_| Some([0.0, 0.0, size[0], size[1]]),
        );
        if prebuilt {
            assert_eq!(built, vec![0, 2, 3, 4, 1], "{size:?}: every zoom, the starting one last");
        } else {
            assert_eq!(built, Vec::<i32>::new(), "{size:?}: no zoom prebuilt");
            assert_eq!(visited, Vec::<i32>::new(), "{size:?}: the camera stays on the starting zoom");
            assert!(drv.offscreen.borrow().is_empty(), "{size:?}: nothing captured");
            assert_eq!(dc.zoom(), 1);
        }
        set_port_static_scene_driver(None);
    }
}

/// Behaviour: the prebuild order lists the other zooms first and ends with the city's initial zoom.
/// Why: the model maker keeps the models of the last zoom visited; when that is not the initial
/// zoom, the background loader swapped them one batch at a time after the city view came up and
/// each swap recaptured the resident scene (dozens of 1.5 s idle captures).
#[test]
fn prebuild_order_ends_with_the_initial_zoom_so_models_match() {
    for start in 0..=4 {
        let order = port_prebuild_order(start);
        assert_eq!(*order.last().unwrap(), start);
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
    }
    assert_eq!(port_prebuild_order(2), vec![0, 1, 3, 4, 2]);
}

/// Behaviour: a terrain redisplay arriving after the draw grace of a zoom swap is still dropped
/// while such messages keep coming (up to a hard limit), and a real edit after the window marks
/// the slots.
/// Why: late redisplays of the swap's cells marked the resident whole-city scene minor and had it
/// captured again (about 470 ms) once the camera stood still.
#[test]
fn late_terrain_redisplay_after_a_swap_does_not_mark_the_slot_but_a_real_edit_does() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let key = classic(2, 0);
    r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([0.0, 0.0, 1000.0, 1000.0], true));
    r.port_begin_zoom_swap(2, 0);
    r.port_end_zoom_swap(2, 0);
    // The draw grace ran out, the time window has not.
    r.st.borrow_mut().port_swap_grace = 0;
    assert!(r.port_terrain_redisplay_suppressed(), "a late message inside the window");
    // The window is over (and past its limit): a real edit goes through.
    let past = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1)).unwrap();
    r.st.borrow_mut().port_swap_grace_window = Some((past, past));
    assert!(!r.port_terrain_redisplay_suppressed());
    assert!(r.st.rd(|s| s.port_swap_grace_window).is_none());
    r.st.borrow_mut().viewport_width = 1280;
    r.st.borrow_mut().viewport_height = 720;
    r.port_terrain_edit([-500, -500, -400, -400], 0, Some([900.0, 0.0, 900.0, 916.0, 10.0, 916.0]));
    let st = slot(&r, key);
    assert!(st.edit_dirty && st.minor_dirty, "a real terrain edit marks the slot at once");
}

/// Behaviour: the quiet window stays open while messages arrive but never passes its limit.
/// Why: a real terrain edit must not be dropped for longer than a bounded time.
#[test]
fn terrain_redisplay_quiet_window_is_extended_by_messages_but_capped() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let now = std::time::Instant::now();
    let limit = now + std::time::Duration::from_millis(100);
    r.st.borrow_mut().port_swap_grace_window = Some((now + std::time::Duration::from_millis(50), limit));
    assert!(r.port_terrain_redisplay_suppressed());
    let (until, lim) = r.st.rd(|s| s.port_swap_grace_window).unwrap();
    assert_eq!(lim, limit);
    assert!(until > now + std::time::Duration::from_millis(50) && until <= limit, "extended, capped by the limit");
}

/// Behaviour: background-loader swaps in the region of a slot captured from its zoom's own models
/// do not make it minor-dirty; on a slot that was not, they do; real city edits always do.
/// Why: those swaps redraw the models the scene was captured from, yet forced a whole-city recapture.
#[test]
fn own_zoom_swap_hits_do_not_mark_a_slot_minor_dirty() {
    framework::clock::set_deterministic(false);
    let r = Render3D::new();
    let (own, other, edited) = (classic(2, 0), classic(3, 0), classic(1, 0));
    for k in [own, other, edited] {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 1000.0, 1000.0], true));
    }
    r.port_static_slots.borrow_mut().get_mut(&own).unwrap().own_models = true;
    r.port_static_slots.borrow_mut().get_mut(&edited).unwrap().own_models = true;
    for k in [own, other, edited] {
        r.port_static_slots.borrow_mut().get_mut(&k).unwrap().swap_hits = 40;
    }
    r.port_static_slots.borrow_mut().get_mut(&edited).unwrap().hits = 1;
    r.port_flush_static_hits();
    assert!(!slot(&r, own).minor_dirty, "own models: swap hits ignored");
    assert!(slot(&r, other).minor_dirty, "a slot not captured from its own models stays refreshed");
    assert!(slot(&r, edited).minor_dirty, "a real edit marks even an own-models slot");
}

/// Behaviour: visiting a snapshot of a view object list reuses one buffer across frames and
/// leaves it empty (holding no object) afterwards.
/// Why: the per-frame update cloned the list into a new `Vec` twice per frame.
#[test]
fn view_object_snapshot_reuses_its_buffer_and_releases_items() {
    let source = Rc::new(std::cell::RefCell::new(vec![Rc::new(1u32), Rc::new(2), Rc::new(3)]));
    let mut scratch: Vec<Rc<u32>> = Vec::new();
    let mut seen = Vec::new();
    let items: Vec<_> = source.borrow().iter().cloned().collect();
    visit_snapshot(&mut scratch, items.into_iter(), |o| {
        seen.push(**o);
        // The source changes during the visit; the snapshot is unaffected.
        source.borrow_mut().clear();
    });
    assert_eq!(seen, vec![1, 2, 3]);
    assert!(scratch.is_empty());
    let cap = scratch.capacity();
    assert!(cap >= 3);
    source.borrow_mut().extend([Rc::new(9u32), Rc::new(8)]);
    let items: Vec<_> = source.borrow().iter().cloned().collect();
    visit_snapshot(&mut scratch, items.into_iter(), |_| {});
    assert_eq!(scratch.capacity(), cap, "no new allocation");
    assert!(source.borrow().iter().all(|o| Rc::strong_count(o) == 1), "no item kept alive");
}

/// A moment well past the minor-change cooldown and the tile refresh interval.
fn long_ago() -> std::time::Instant {
    std::time::Instant::now().checked_sub(PORT_STATIC_MINOR_COOLDOWN * 4).unwrap()
}

/// Makes slot `key` look captured long ago (its refreshes are due).
fn age(r: &Render3D, key: u64) {
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().last_minor_capture = Some(long_ago());
}

/// Makes the next static draw see a moving camera.
fn move_camera(r: &Render3D) {
    r.st.borrow_mut().port_last_static_camera = Some(([0.0; 16], [0.0; 16]));
}

/// The part keys of slot `key` split as `layout`, in replay order.
fn part_keys(key: u64, layout: &PortTileLayout) -> Vec<u64> {
    (0..layout.parts()).map(|p| port_scene_part_key(key, p, layout.tiles())).collect()
}

/// Clears what `drv` recorded.
fn forget_calls(drv: &TestDriver) {
    drv.captured.borrow_mut().clear();
    drv.replayed.borrow_mut().clear();
    drv.batches.borrow_mut().clear();
    drv.offscreen.borrow_mut().clear();
}

/// A [`renderer_with_classic_view`] at zoom 1 over its 2048 m city, with a quad grid and a
/// viewport, and a driver holding a clean single scene of the whole city in slot `classic(1, 0)`,
/// captured long ago.
fn renderer_with_whole_city_scene() -> (Rc<Render3D>, Rc<TestDriver>) {
    let r = renderer_with_classic_view(1);
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    r.st.borrow_mut().viewport_width = 1280;
    r.st.borrow_mut().viewport_height = 720;
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let mut st = PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true);
    st.last_minor_capture = Some(long_ago());
    r.port_static_slots.borrow_mut().insert(classic(1, 0), st);
    drv.slots.borrow_mut().insert(classic(1, 0));
    (r, drv)
}

/// [`renderer_with_whole_city_scene`] after a minor change split its scene into parts, with the
/// driver's records cleared and the split scene due for a refresh.
fn renderer_with_split_scene() -> (Rc<Render3D>, Rc<TestDriver>, PortTileLayout) {
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().minor_dirty = true;
    r.port_draw_static(&*r.dc());
    let st = slot(&r, key);
    let layout = st.tiles.expect("the scene is split");
    assert_eq!(st.parts_unbuilt, 0, "every part built");
    forget_calls(&drv);
    age(&r, key);
    (r, drv, layout)
}

/// Behaviour: a region is split into world-aligned square tiles whose side is the smallest
/// multiple of 256 m giving at most the budgeted count; one tile is no split. The tiles lie inside
/// the region, every point belongs to exactly one tile (points outside go to the nearest edge
/// tile), and the part keys never collide with each other, with logical slots or with region-tile
/// slots.
/// Why: a part per tile is a driver slot of its own, and the driver keeps at most 16 city slots.
#[test]
fn tile_layout_splits_a_region_into_at_most_the_budgeted_tiles() {
    let side = |r: [f32; 4], n: usize| PortTileLayout::new(r, n).map(|l| (l.side, l.cols, l.rows));
    assert_eq!(side([0.0, 0.0, 4096.0, 4096.0], 9), Some((1536.0, 3, 3)));
    assert_eq!(side([0.0, 0.0, 2048.0, 2048.0], 9), Some((768.0, 3, 3)));
    assert_eq!(side([0.0, 0.0, 1839.0, 4096.0], 9), Some((1024.0, 2, 4)));
    assert_eq!(side([0.0, 0.0, 2048.0, 2048.0], 4), Some((1024.0, 2, 2)));
    assert_eq!(side([0.0, 0.0, 2048.0, 2048.0], 1), None, "one tile is no split");
    assert_eq!(side([0.0, 0.0, 200.0, 200.0], 9), None, "smaller than one tile");

    let region = [100.0, 300.0, 1900.0, 2000.0];
    let l = PortTileLayout::new(region, 9).unwrap();
    assert!(l.tiles() >= 2 && l.tiles() <= 9);
    assert_eq!(l.parts(), l.tiles() + 2, "a ground part before the tiles and one after");
    for i in 0..l.tiles() {
        let t = l.tile_rect(i);
        assert!(port_region_contains(&region, &t) && t[0] < t[2] && t[1] < t[3], "tile {i}: {t:?}");
    }
    for (x, z) in [(100.0, 300.0), (1899.0, 1999.0), (1000.0, 1000.0), (768.0, 768.0)] {
        let owners: Vec<usize> = (0..l.tiles())
            .filter(|&i| {
                let t = l.tile_rect(i);
                x >= t[0] && z >= t[1] && (x < t[2] || t[2] == region[2]) && (z < t[3] || t[3] == region[3])
            })
            .collect();
        assert_eq!(owners, vec![l.tile_of(x, z)], "({x}, {z}) has one owner");
    }
    assert_eq!(l.tile_of(-500.0, -500.0), 0, "outside: the nearest edge tile");
    assert_eq!(l.tile_of(9000.0, 9000.0), l.tiles() - 1);

    let base = classic(4, 3) | port_static_slot_key(CameraMode::Orthographic, 4, 3);
    let keys: Vec<u64> = (0..l.parts()).map(|p| port_scene_part_key(base, p, l.tiles())).collect();
    let unique: std::collections::HashSet<u64> = keys.iter().copied().collect();
    assert_eq!(unique.len(), keys.len(), "distinct part keys");
    for k in keys {
        assert!(k != base && k >> 24 != 0, "{k:#x} is not a logical slot");
        assert!(!graphic::wgpu_driver::render::retained::is_region_tile_slot(k), "{k:#x} is not a region-tile slot");
    }
}

/// Behaviour: in live play, a minor change of a large resident scene, due for its refresh while the
/// camera stands still, splits the scene into a ground part, tiles and a late ground part instead
/// of capturing it again whole. The parts are captured offscreen and the frame replays them all in
/// one batch, in draw order; the single scene is dropped. A clean split scene then replays as one
/// batch without any capture.
/// Why: in Speed 3 every growth marked the whole-city scene stale and its refresh captured the
/// whole city again, a 490-1000 ms stall on a 4 km city.
#[test]
fn a_minor_refresh_of_a_large_scene_splits_it_into_parts_replayed_in_one_batch() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().minor_dirty = true;
    r.port_draw_static(&*r.dc());
    let st = slot(&r, key);
    let layout = st.tiles.expect("the whole-city scene is split");
    assert_eq!(layout.region, [0.0, 0.0, 2048.0, 2048.0]);
    assert_eq!((layout.side, layout.tiles()), (512.0, 16), "the smallest tiles the driver's free slots allow");
    let parts = part_keys(key, &layout);
    assert_eq!((st.parts_unbuilt, st.parts_dirty), (0, 0));
    assert!(!st.dirty && !st.minor_dirty && !st.edit_dirty, "the parts show the city as it is now");
    let offscreen: Vec<u64> = drv.offscreen.borrow().iter().map(|&(k, _)| k).collect();
    assert_eq!(offscreen, parts, "every part captured offscreen, once");
    assert_eq!(*drv.batches.borrow(), vec![parts.clone()], "one batch: ground, tiles, late ground");
    assert!(!drv.slots.borrow().contains(&key), "the single scene is dropped");
    assert!(drv.slots.borrow().len() <= graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS);

    forget_calls(&drv);
    r.port_draw_static(&*r.dc());
    assert!(drv.captured.borrow().is_empty(), "a clean split scene: no capture");
    assert_eq!(*drv.batches.borrow(), vec![parts]);
    set_port_static_scene_driver(None);
}

/// Behaviour: a city edit marks only the tile part owning the centre of its box; an edit outside
/// the scene marks nothing. While the camera moves the stale parts are replayed; once it stands
/// still past the cooldown only the marked part is captured again, and the frame still replays
/// every part in one batch.
/// Why: a growth refreshes one tile (about a ninth of the city) instead of the whole city.
#[test]
fn a_city_edit_dirties_and_refreshes_only_the_part_that_owns_it() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let far = model_at(3000.0, 3000.0);
    let ge = add_to_grid(&r, &far, 4);
    r.full_view_update.set(true);
    queue(&r, &ge, &far, 0);
    r.process_model_change_queue();
    r.port_flush_static_hits();
    assert_eq!(slot(&r, key).parts_dirty, 0, "outside the scene: nothing");

    let house = model_at(100.0, 100.0);
    let ge = add_to_grid(&r, &house, 4);
    queue(&r, &ge, &house, 0);
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    let owner = 1 + layout.tile_of(105.0, 105.0);
    let st = slot(&r, key);
    assert_eq!(st.parts_dirty, 1 << owner, "only the owning tile");
    assert!(!st.dirty, "never a major change");

    move_camera(&r);
    r.port_draw_static(&*r.dc());
    assert!(drv.captured.borrow().is_empty(), "moving: replayed as it is");
    assert_eq!(*drv.batches.borrow(), vec![part_keys(key, &layout)]);

    forget_calls(&drv);
    age(&r, key);
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![port_scene_part_key(key, owner, layout.tiles())], "that part alone");
    assert_eq!(*drv.batches.borrow(), vec![part_keys(key, &layout)]);
    let st = slot(&r, key);
    assert_eq!(st.parts_dirty, 0);
    assert!(!st.edit_dirty && st.edits.known().is_none(), "nothing stale is left");
    set_port_static_scene_driver(None);
}

/// Behaviour: redisplayed terrain marks only the two ground parts of a split scene, and only those
/// are captured again.
/// Why: a growth's lot and shadow overlays change the ground, not the other tiles' buildings.
#[test]
fn a_terrain_edit_refreshes_only_the_ground_parts() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    r.port_terrain_edit([10, 10, 20, 20], 0, Some([100.0, 0.0, 100.0, 110.0, 5.0, 110.0]));
    let ground = 1 | (1 << (layout.parts() - 1));
    assert_eq!(slot(&r, key).parts_dirty, ground);
    r.port_draw_static(&*r.dc());
    let expected =
        vec![port_scene_part_key(key, 0, layout.tiles()), port_scene_part_key(key, layout.parts() - 1, layout.tiles())];
    assert_eq!(*drv.captured.borrow(), expected);
    assert_eq!(slot(&r, key).parts_dirty, 0);
    set_port_static_scene_driver(None);
}

/// Behaviour: a split counts the driver slots every other resident scene takes (and the single
/// scene it replaces while it builds) and never takes more than are left of the driver's city
/// slots; with too few left the scene is captured again whole, as before.
/// Why: past its slot count the driver evicts the least recently used scenes, the other zooms'.
#[test]
fn a_split_never_takes_more_driver_slots_than_are_free() {
    framework::clock::set_deterministic(false);
    let max = graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS;
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    // Other scenes leaving 7 slots: the single scene, the 2 ground parts and 4 tiles.
    let others: Vec<u64> = (0..max as u64 - 7).map(|z| 0x1000 + z).collect();
    for &k in &others {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true));
        drv.slots.borrow_mut().insert(k);
    }
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().minor_dirty = true;
    r.port_draw_static(&*r.dc());
    let layout = slot(&r, key).tiles.expect("split");
    assert_eq!(layout.tiles(), 4, "the slots left past the others, the single scene and the ground parts: 2 x 2 tiles");
    assert!(others.len() + 1 + layout.parts() <= max);
    assert!(drv.slots.borrow().len() <= max);
    set_port_static_scene_driver(None);

    let (r, drv) = renderer_with_whole_city_scene();
    for z in 0..max as u64 - 2 {
        r.port_static_slots.borrow_mut().insert(0x100 + z, PortStaticSlotState::captured([0.0; 4], true));
        drv.slots.borrow_mut().insert(0x100 + z);
    }
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().minor_dirty = true;
    r.port_draw_static(&*r.dc());
    assert!(slot(&r, key).tiles.is_none(), "no room: not split");
    assert_eq!(*drv.captured.borrow(), vec![key], "captured again whole");
    set_port_static_scene_driver(None);
}

/// Behaviour: a split scene counts as resident (for the zoom loader and the proxy) only while the
/// driver holds every part; a part the driver lost is captured again on the next draw, even while
/// the camera moves, and then the scene is resident again.
/// Why: replaying a split scene with a part missing would leave a hole in the city.
#[test]
fn a_split_scene_is_resident_only_with_every_part_and_a_lost_part_is_captured_again() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let needed = r.port_static_needed_region().unwrap();
    assert!(r.port_has_cached_zoom_scene_for(1, 0, &needed));
    let lost = port_scene_part_key(key, 2, layout.tiles());
    drv.slots.borrow_mut().remove(&lost);
    assert!(!r.port_has_cached_zoom_scene_for(1, 0, &needed), "a part is gone");
    move_camera(&r);
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![lost], "only the lost part");
    assert!(r.port_has_cached_zoom_scene_for(1, 0, &needed));
    set_port_static_scene_driver(None);
}

/// Behaviour: when the driver refuses to replay one part of a batch, that part is drawn from the
/// grid in the same frame and marked stale, so it is captured again later; the other parts stay
/// as they are.
/// Why: a refused part must neither leave a hole nor cost a whole capture.
#[test]
fn a_refused_part_is_drawn_from_the_grid_and_refreshed_later() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let refused = port_scene_part_key(key, 3, layout.tiles());
    drv.refuse_replay.borrow_mut().insert(refused);
    move_camera(&r);
    r.port_draw_static(&*r.dc());
    assert!(drv.captured.borrow().is_empty());
    assert_eq!(slot(&r, key).parts_dirty, 1 << 3);
    drv.refuse_replay.borrow_mut().clear();
    age(&r, key);
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![refused]);
    set_port_static_scene_driver(None);
}

/// Behaviour: deterministic runs never split a scene (nor replay one).
/// Why: `scenarios -- diff` must stay bit-exact with the original.
#[test]
fn deterministic_runs_never_split_a_scene() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().minor_dirty = true;
    framework::clock::set_deterministic(true);
    r.port_draw_static(&*r.dc());
    framework::clock::set_deterministic(false);
    assert!(slot(&r, key).tiles.is_none());
    assert!(drv.captured.borrow().is_empty() && drv.batches.borrow().is_empty());
    set_port_static_scene_driver(None);
}

/// [`renderer_with_split_scene`] taken back to the middle of its split: the last two parts not
/// captured yet and the single scene held again by the driver. Returns those parts' bits.
fn renderer_with_split_being_built() -> (Rc<Render3D>, Rc<TestDriver>, PortTileLayout, u64) {
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let unbuilt = (1u64 << (layout.parts() - 1)) | (1 << (layout.parts() - 2));
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().parts_unbuilt = unbuilt;
    for p in &part_keys(key, &layout)[layout.parts() - 2..] {
        drv.slots.borrow_mut().remove(p);
    }
    drv.slots.borrow_mut().insert(key);
    (r, drv, layout, unbuilt)
}

/// Behaviour: in live play, a model-change batch of [`PORT_STATIC_MAJOR_HITS`] or more static
/// changes inside a large scene whose split is still being built is minor: the layout and the parts
/// already built are kept (only the one owning the changes is marked stale), the split goes on with
/// the parts left, and the scene is never captured again whole.
/// Why: a growth batch every couple of sim seconds marked a half-split 4 km scene major; its whole
/// capture (470-560 ms) dropped the tiles built so far and the scene was captured whole again after
/// every later batch instead of being split.
#[test]
fn a_sim_batch_keeps_a_split_being_built_and_never_captures_the_scene_whole() {
    framework::clock::set_deterministic(false);
    let (r, drv, layout, unbuilt) = renderer_with_split_being_built();
    let key = classic(1, 0);
    let many: Vec<_> = (0..PORT_STATIC_MAJOR_HITS)
        .map(|i| {
            let m = model_at(100.0 + i.to_f32_lossy(), 100.0);
            let ge = add_to_grid(&r, &m, 4 | 8);
            (m, ge)
        })
        .collect();
    r.full_view_update.set(true);
    for (m, ge) in &many {
        queue(&r, ge, m, 3);
    }
    r.process_model_change_queue();
    r.full_view_update.set(false);
    let owner = 1 + layout.tile_of(130.0, 100.0);
    let st = slot(&r, key);
    assert!(!st.dirty && st.minor_dirty, "a batch at known places is minor");
    assert_eq!(st.tiles, Some(layout), "the layout is kept");
    assert_eq!((st.parts_unbuilt, st.parts_dirty), (unbuilt, 1 << owner), "built parts kept, the owner marked");

    age(&r, key);
    r.port_draw_static(&*r.dc());
    assert!(!drv.captured.borrow().contains(&key), "never captured again whole");
    let st = slot(&r, key);
    assert_eq!(st.parts_unbuilt, 0, "the split went on");
    assert_eq!(st.tiles, Some(layout));
    for p in &part_keys(key, &layout)[..layout.parts() - 2] {
        assert!(!drv.captured.borrow().contains(p), "built part {p:#x} not captured again");
        assert!(drv.slots.borrow().contains(p), "built part {p:#x} kept");
    }
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play, the same batch inside a large single scene (one its next refresh
/// splits) is minor, and the scene's refresh splits it instead of capturing it whole; a small scene
/// is still major.
/// Why: a 4 km scene marked major by every sim batch was captured whole (470-560 ms) and never got
/// the still, minor refresh that splits it.
#[test]
fn a_sim_batch_on_a_large_single_scene_leads_to_a_split_not_a_whole_capture() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    let small = classic(2, 0);
    r.port_static_slots.borrow_mut().insert(small, PortStaticSlotState::captured([0.0, 0.0, 512.0, 512.0], true));
    let many: Vec<_> = (0..PORT_STATIC_MAJOR_HITS)
        .map(|i| {
            let m = model_at(100.0 + i.to_f32_lossy(), 100.0);
            let ge = add_to_grid(&r, &m, 4 | 8);
            (m, ge)
        })
        .collect();
    r.full_view_update.set(true);
    for (m, ge) in &many {
        queue(&r, ge, m, 3);
    }
    r.process_model_change_queue();
    r.full_view_update.set(false);
    assert!(!slot(&r, key).dirty && slot(&r, key).minor_dirty, "large: minor");
    assert!(slot(&r, small).dirty, "small: major, as before");

    r.port_draw_static(&*r.dc());
    assert!(!drv.captured.borrow().contains(&key), "not captured whole");
    assert!(slot(&r, key).tiles.is_some(), "split instead");
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play, redisplayed terrain at a known place whose dirty rectangle covers a
/// quarter of the viewport or more leaves a large scene minor (and edited) and marks only a split
/// scene's ground parts; a small scene is still major, and so is the same rectangle without a known
/// place.
/// Why: a growth's large terrain redisplay marked every scene major, so the 4 km scene being split
/// was captured whole again and its built tiles dropped.
#[test]
fn a_large_located_terrain_edit_never_captures_a_large_scene_whole() {
    framework::clock::set_deterministic(false);
    let (r, _drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    let small = classic(2, 0);
    r.port_static_slots.borrow_mut().insert(small, PortStaticSlotState::captured([0.0, 0.0, 512.0, 512.0], true));
    let large = [0, 0, 1280, 400];
    r.port_terrain_edit(large, 0, Some([100.0, 0.0, 100.0, 900.0, 5.0, 900.0]));
    let st = slot(&r, key);
    assert!(!st.dirty && st.minor_dirty && st.edit_dirty, "large scene: minor, edited");
    assert!(slot(&r, small).dirty, "small scene: major");
    assert!(!r.st.rd(|s| s.port_located_dirty), "the located scope ends with the edit");

    clean(&r, key);
    r.full_view_update.set(false);
    r.port_terrain_dirty_rectangle(large, 0);
    assert!(slot(&r, key).dirty, "no known place: major, as before");
    set_port_static_scene_driver(None);

    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    r.port_terrain_edit(large, 0, Some([100.0, 0.0, 100.0, 900.0, 5.0, 900.0]));
    let st = slot(&r, key);
    assert!(!st.dirty, "a split scene keeps its parts");
    assert_eq!(st.parts_dirty, layout.ground_mask(), "only the ground parts");
    r.port_draw_static(&*r.dc());
    assert!(!drv.captured.borrow().contains(&key));
    assert!(drv.captured.borrow().len() <= 2, "at most the two ground parts");
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play, a dirty area overflow while a change at a known place is queued (a full
/// view update, reason 4) leaves a large scene minor; outside such a change it is major.
/// Why: a burst of redisplayed terrain overflowed the dirty area and the full view update it forced
/// marked the 4 km scene major (a whole capture).
#[test]
fn a_located_dirty_area_overflow_leaves_a_large_scene_minor() {
    framework::clock::set_deterministic(false);
    let (r, _drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    r.port_with_located_dirty(|| r.do_full_view_update(4));
    assert!(!slot(&r, key).dirty && slot(&r, key).minor_dirty);
    clean(&r, key);
    r.full_view_update.set(false);
    r.do_full_view_update(4);
    assert!(slot(&r, key).dirty);
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play, a Classic pan (a pending pixel move) over a resident, clean scene that
/// covers the moved view asks for a whole-view redraw (which replays the scene) instead of shifting
/// the backing store and drawing the uncovered strips from the grid; the scene keeps its state, the
/// move is cleared and the loader is told a pan frame ran. A major-dirty or missing scene, or a
/// deterministic run, takes the original's path.
/// Why: a keyboard scroll over a dense 4 km city at a far zoom drew its strips from the grid in
/// 28-47 ms frames; the resident scene replays in a few milliseconds.
#[test]
fn a_classic_pan_over_a_resident_scene_replays_it() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    let pan = |r: &Render3D| {
        port_take_pan_frame();
        r.full_view_update.set(false);
        r.backing_store_valid.set(true);
        r.st.borrow_mut().camera_move_x = 12;
        r.st.borrow_mut().camera_move_y = -30;
        let done = r.take_camera_move();
        assert_eq!((r.st.rd(|s| s.camera_move_x), r.st.rd(|s| s.camera_move_y)), (0, 0), "the move is taken");
        (done, port_take_pan_frame())
    };
    assert!(r.port_classic_pan_replays());
    assert_eq!(pan(&r), (false, true), "a whole-view redraw of a pan frame");
    assert!(r.full_view_update.get() && !r.backing_store_valid.get());
    let st = slot(&r, key);
    assert!(!st.dirty && !st.minor_dirty && !st.capture_failed, "the scene is kept");
    r.port_draw_static(&*r.dc());
    assert!(drv.captured.borrow().is_empty(), "replayed, not captured");
    assert_eq!(*drv.replayed.borrow(), vec![key]);

    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().dirty = true;
    assert!(!r.port_classic_pan_replays(), "a major-dirty scene");
    clean(&r, key);
    drv.slots.borrow_mut().remove(&key);
    assert!(!r.port_classic_pan_replays(), "not resident");
    drv.slots.borrow_mut().insert(key);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().region = [0.0, 0.0, 16.0, 16.0];
    assert!(!r.port_classic_pan_replays(), "the moved view is not covered");
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().region = [0.0, 0.0, 2048.0, 2048.0];
    framework::clock::set_deterministic(true);
    assert!(!r.port_classic_pan_replays(), "deterministic runs");
    assert!(!pan(&r).1, "the original's path");
    framework::clock::set_deterministic(false);
    set_port_static_scene_driver(None);
}

/// A free camera at `pitch_deg` degrees of pitch and `distance` metres from (2048, 0, 2048), with
/// the default 45 degree lens, 16:9.
fn free_camera_at(pitch_deg: f32, distance: f32) -> FreeCameraState {
    let mut fc = FreeCameraState::default();
    fc.set_aspect(16.0 / 9.0);
    let pose = FreeCameraPose {
        target: [2048.0, 0.0, 2048.0],
        distance,
        yaw: 0.6,
        pitch: pitch_deg.to_radians(),
        ..fc.pose()
    };
    assert!(fc.set_pose(pose));
    assert!((fc.pose().pitch - pitch_deg.to_radians()).abs() < 1e-4, "pitch kept");
    assert!((fc.lens().fov_y_deg - 45.0).abs() < 1e-4);
    fc
}

/// Behaviour: in live play a Free / Orthographic camera's model-load rectangle is what it really
/// sees (its frustum cut by the altitude slab and the city): at 15 degrees of pitch from 400 m it
/// holds every ground point seen through the viewport, far past the classic +/-320 m around the
/// focus. Classic and deterministic runs keep the original rectangle.
/// Why: a low Free camera saw unloaded ground (no buildings) beyond a few hundred metres.
#[test]
fn a_port_camera_loads_models_over_its_whole_forward_view() {
    framework::clock::set_deterministic(false);
    let vp = free_camera_at(15.0, 400.0).view_proj();
    let r = renderer_with_port_camera(Some(vp), 0);
    r.st.borrow_mut().city_size = [4096.0, 4096.0];
    let rect = r.port_load_rect().expect("a port camera has a load rectangle");
    assert!(port_region_contains(&[0.0, 0.0, 4096.0, 4096.0], &rect), "inside the city: {rect:?}");
    let seen: Vec<[f32; 3]> = visible_ground(&vp)
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| (0.0..=4096.0).contains(&p[0]) && (0.0..=4096.0).contains(&p[2]))
        .collect();
    assert!(seen.len() > 20, "the camera sees the city");
    for p in &seen {
        assert!(
            p[0] >= rect[0] - 0.5 && p[0] <= rect[2] + 0.5 && p[2] >= rect[1] - 0.5 && p[2] <= rect[3] + 0.5,
            "{p:?} outside {rect:?}"
        );
    }
    assert!((rect[2] - rect[0]).max(rect[3] - rect[1]) > 1500.0, "far past +/-320 m: {rect:?}");

    let classic_r = renderer_with_port_camera(None, 0);
    assert_eq!(classic_r.port_load_rect(), None, "Classic keeps the original rectangle");
    framework::clock::set_deterministic(true);
    assert_eq!(r.port_load_rect(), None, "deterministic keeps the original rectangle");
    framework::clock::set_deterministic(false);
}

/// Puts `r` in camera mode `mode` and hands its camera to the view utilities.
fn set_mode(r: &Render3D, mode: CameraMode) {
    let cc = crate::camera_control::CameraControlImpl::new();
    cc.camera_mode.set(mode);
    *r.camera_control.borrow_mut() = Some(cc as Rc<dyn RenderCameraControl>);
    r.port_sync_camera_footprint();
}

/// Behaviour: in Free mode, a view that leaves its resident scene captures the whole city (when the
/// driver's VRAM budget holds it) and replays it, so later orbits replay without capturing; a city
/// too large for the budget is refused once and the view is captured padded as before.
/// Why: perspective orbits left the 128-224 m padded region every few degrees: capture storms.
#[test]
fn free_mode_takes_the_whole_city_after_leaving_its_scene() {
    framework::clock::set_deterministic(false);
    for too_large in [false, true] {
        let r = renderer_with_classic_view(1);
        *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
        set_mode(&r, CameraMode::Free);
        let drv = Rc::new(TestDriver::default());
        set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
        let key = port_static_slot_key(CameraMode::Free, 1, 0);
        r.port_static_slots.borrow_mut().insert(key, PortStaticSlotState::captured([0.0, 0.0, 10.0, 10.0], true));
        drv.slots.borrow_mut().insert(key);
        if too_large {
            drv.sizes.borrow_mut().insert(key, u64::MAX);
        }
        r.port_draw_static(&*r.dc());
        let whole = [0.0, 0.0, 2048.0, 2048.0];
        if too_large {
            assert!(r.port_static_slot(key).is_none_or(|st| st.region != whole), "refused");
            drv.sizes.borrow_mut().clear();
            r.port_draw_static(&*r.dc());
            let st = slot(&r, key);
            assert!(st.region != whole && !st.capture_failed, "captured padded: {:?}", st.region);
        } else {
            assert_eq!(slot(&r, key).region, whole);
            assert!(drv.offscreen.borrow().iter().any(|&(k, _)| k == key), "captured within the budget");
            assert_eq!(*drv.replayed.borrow(), vec![key], "and shown");
        }
        set_port_static_scene_driver(None);
    }
}

/// Behaviour: the city-load prebuild also runs in Free mode, building the Free slot of every zoom.
/// Why: the first frame in Free and every new zoom bucket paid a capture.
#[test]
fn prebuild_also_runs_in_free_mode() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    set_mode(&r, CameraMode::Free);
    let dc = r.dc();
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let built = r.port_prebuild_zoom_scenes_with(
        |z| dc.set_zoom_and_rotation_fields(z, 0),
        |_| Some([0.0, 0.0, 2048.0, 2048.0]),
    );
    assert_eq!(built.len(), 5, "every zoom");
    for z in 0..=4 {
        let key = port_static_slot_key(CameraMode::Free, z, 0);
        assert!(drv.slots.borrow().contains(&key), "Free zoom {z} resident");
        assert!(!slot(&r, key).capture_failed);
    }
    set_port_static_scene_driver(None);
}

/// Behaviour: in Free mode a zoom bucket without its own scene may borrow another rotation's
/// resident scene as its proxy, preferring the same rotation; Classic never crosses rotations.
/// Why: a rotation-bucket change of an orbit drew the half-swapped grid until its swap finished.
#[test]
fn free_mode_proxies_across_rotations_preferring_the_same_one() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    set_mode(&r, CameraMode::Free);
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let free = |z, rot| port_static_slot_key(CameraMode::Free, z, rot);
    let insert = |k: u64| {
        r.port_static_slots.borrow_mut().insert(k, PortStaticSlotState::captured([0.0, 0.0, 2048.0, 2048.0], true));
        drv.slots.borrow_mut().insert(k);
    };
    let needed = [400.0, 400.0, 600.0, 600.0];
    insert(free(2, 1));
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(free(2, 1)), "another rotation");
    insert(free(3, 0));
    assert_eq!(r.port_find_proxy_zoom_scene_for(2, 0, &needed), Some(free(3, 0)), "the same rotation first");
    set_port_static_scene_driver(None);
}

/// Behaviour: a static draw of a moving port camera tells the frame to skip saving the backing
/// store; a still one (or Classic, or a deterministic run) saves it.
/// Why: a moving Free / Orthographic camera redraws every frame anyway, and the full-screen save
/// cost a blit per frame for nothing.
#[test]
fn a_moving_port_camera_skips_the_backing_store_save() {
    framework::clock::set_deterministic(false);
    for mode in [CameraMode::Free, CameraMode::Classic] {
        let r = renderer_with_classic_view(1);
        set_mode(&r, mode);
        let drv = Rc::new(TestDriver::default());
        set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
        r.port_draw_static(&*r.dc());
        assert!(!r.port_skip_backing_store_save(), "{mode:?}: the first draw saves");
        move_camera(&r);
        r.port_draw_static(&*r.dc());
        assert_eq!(r.port_skip_backing_store_save(), mode != CameraMode::Classic, "{mode:?} moving");
        r.port_draw_static(&*r.dc());
        assert!(!r.port_skip_backing_store_save(), "{mode:?}: settled, saved once");
        move_camera(&r);
        r.port_draw_static(&*r.dc());
        framework::clock::set_deterministic(true);
        assert!(!r.port_skip_backing_store_save(), "deterministic: always saved");
        framework::clock::set_deterministic(false);
        set_port_static_scene_driver(None);
    }
}

/// Behaviour: with a perspective port camera and a view cutoff, the dynamic view walks only the
/// grid around the eye within that distance (and the retained scenes are told the same limit);
/// without a cutoff, with an orthographic camera or in a deterministic run it walks the frustum's
/// whole rectangle.
/// Why: at a low pitch the frustum's rectangle is the whole city, and every vehicle in it was drawn
/// though the fog hides it.
#[test]
fn a_perspective_view_cutoff_limits_the_dynamic_view() {
    framework::clock::set_deterministic(false);
    let vp = free_camera_at(15.0, 400.0).view_proj();
    let r = renderer_with_port_camera(Some(vp), 0);
    r.st.borrow_mut().city_size = [4096.0, 4096.0];
    let full = r.get_visible_container_rect(2);
    assert_eq!(r.port_dynamic_view_rect(), full, "no cutoff");
    set_port_view_cutoff(Some(600.0));
    let near = r.port_dynamic_view_rect();
    let area = |c: [f32; 4]| (c[2] - c[0]) * (c[3] - c[1]);
    assert!(area(near) < area(full) * 0.8, "clamped: {near:?} vs {full:?}");
    assert!(near[0] >= full[0] && near[1] >= full[1] && near[2] <= full[2] && near[3] <= full[3]);
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    let mut q = [2048.0, 0.0, 2048.0];
    cell.borrow().project_point_to_fixed_view_coordinates(&mut q);
    let (cx, cy) = (r.st.rd(|s| s.container_offset_x)[0] + q[0], r.st.rd(|s| s.container_offset_y)[0] - q[1]);
    assert!(cx >= near[0] && cx <= near[2] && cy >= near[1] && cy <= near[3], "the target 400 m away is kept");
    set_port_vehicle_fade_distance(Some(200.0));
    let fade = r.port_dynamic_view_rect();
    assert!(area(fade) < area(near), "the vehicle fade is nearer still");
    set_port_vehicle_fade_distance(None);
    assert_eq!(r.port_view_cutoff(), Some(600.0), "the retained scenes' limit");
    framework::clock::set_deterministic(true);
    assert_eq!(r.port_dynamic_view_rect(), full, "deterministic");
    assert_eq!(r.port_view_cutoff(), None);
    framework::clock::set_deterministic(false);
    set_port_view_cutoff(None);

    let mut ortho = ::av_scene3d::camera::Camera::new();
    ortho.init();
    ortho.set_viewport(1280.0, 720.0);
    ortho.set_ortho(-900.0, 900.0, -500.0, 500.0, 10.0, 9000.0);
    ortho.set_position([3548.0, 1400.0, 3548.0]);
    ortho.look_at([2048.0, 0.0, 2048.0], [0.0, 1.0, 0.0]);
    let proj = *ortho.projection_matrix();
    let probe = Render3D::new();
    *probe.camera.borrow_mut() = Some(camera_from_any(&Rc::new(RefCell::new(ortho))));
    let ortho_vp = port_mul4(&proj, &probe.port_camera_view_and_proj().unwrap().0);
    let r = renderer_with_port_camera(Some(ortho_vp), 0);
    set_port_view_cutoff(Some(300.0));
    assert_eq!(r.port_dynamic_view_rect(), r.get_visible_container_rect(2), "orthographic: no eye distance");
    assert_eq!(r.port_view_cutoff(), None);
    set_port_view_cutoff(None);
}

/// A renderer in Free mode over a 16384 x 12288 m giant city, with a quad grid and a perspective
/// camera posed as `fc`.
fn renderer_with_free_perspective(fc: &FreeCameraState) -> Rc<Render3D> {
    let r = renderer_with_giant_classic_view(1);
    let mut cam = ::av_scene3d::camera::Camera::new();
    cam.init();
    cam.set_viewport(1280.0, 720.0);
    cam.set_ortho(-400.0, 400.0, -300.0, 300.0, 10.0, 9000.0);
    let lens = fc.lens();
    assert!(cam.set_port_perspective(lens.fov_y_deg.to_radians(), 16.0 / 9.0, lens.near, lens.far));
    assert!(cam.set_port_view_matrix(&fc.view_matrix(), fc.pose().target));
    *r.camera.borrow_mut() = Some(camera_from_any(&Rc::new(RefCell::new(cam))));
    set_mode(&r, CameraMode::Free);
    r
}

/// Behaviour: with a view cutoff, a low Free camera over a giant city captures (and needs) only the
/// region within the eye-centred cutoff square plus the capture pad, and a second draw of the same
/// view replays that scene; without a cutoff it takes the frustum's whole rectangle.
/// Why: nothing past the cutoff is drawn, yet at 15 degrees of pitch the capture took everything
/// up to the 16 km far plane, which went past the VRAM cap and left the slot drawn from the grid.
#[test]
fn a_free_capture_is_clipped_to_the_view_cutoff() {
    framework::clock::set_deterministic(false);
    let r = renderer_with_free_perspective(&free_camera_at(15.0, 400.0));
    let drv = Rc::new(TestDriver::default());
    set_port_static_scene_driver(Some(drv.clone() as Rc<dyn PortStaticSceneDriver>));
    let key = port_static_slot_key(CameraMode::Free, 1, 0);
    let side = |g: [f32; 4]| (g[2] - g[0]).max(g[3] - g[1]);

    let cutoff = 600.0;
    let bound = 2.0 * cutoff + 2.0 * PORT_STATIC_CAPTURE_PAD_MAX;
    set_port_view_cutoff(None);
    r.port_draw_static(&*r.dc());
    let wide = side(slot(&r, key).region);
    assert!(wide > 1.5 * bound, "no cutoff: the frustum's whole rectangle ({wide} m)");

    set_port_view_cutoff(Some(cutoff));
    assert_eq!(r.port_view_cutoff(), Some(cutoff), "a perspective camera");
    r.port_mark_static_dirty();
    forget_calls(&drv);
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![key]);
    let st = slot(&r, key);
    assert!(side(st.region) <= bound && side(st.drawn) <= bound, "clipped: {:?} > {bound} m", st.region);
    let needed = r.port_static_needed_region().expect("the camera sees the city");
    assert!(side(needed) <= 2.0 * cutoff + 1.0, "the needed region is clipped too: {needed:?}");

    forget_calls(&drv);
    r.port_draw_static(&*r.dc());
    assert!(drv.captured.borrow().is_empty(), "the same view replays: {:?}", drv.captured.borrow());
    assert_eq!(*drv.replayed.borrow(), vec![key]);
    set_port_view_cutoff(None);
    set_port_static_scene_driver(None);
}

/// Behaviour: while a scene is being split, a still view asks for one full redraw once the part
/// interval has passed since the last parts were captured, and that redraw captures the parts still
/// missing; within the interval or with a moving camera nothing is asked.
/// Why: a still view is never redrawn whole on its own, so the split would stall half built,
/// holding both the single scene and the built parts in VRAM.
#[test]
fn a_split_being_built_goes_on_while_the_view_stands_still() {
    framework::clock::set_deterministic(false);
    let (r, drv) = renderer_with_whole_city_scene();
    let key = classic(1, 0);
    let layout = PortTileLayout::new([0.0, 0.0, 2048.0, 2048.0], 9).unwrap();
    {
        let mut slots = r.port_static_slots.borrow_mut();
        let st = slots.get_mut(&key).unwrap();
        st.tiles = Some(layout);
        st.parts_unbuilt = layout.all_mask() & !1;
        st.last_minor_capture = Some(std::time::Instant::now());
    }
    drv.slots.borrow_mut().insert(port_scene_part_key(key, 0, layout.tiles()));
    r.st.borrow_mut().port_last_static_camera = r.port_camera_view_and_proj();
    assert!(!r.port_refresh_replayed_edit(), "within the part interval");
    age(&r, key);
    move_camera(&r);
    assert!(!r.port_refresh_replayed_edit(), "the camera moved");
    r.st.borrow_mut().port_last_static_camera = r.port_camera_view_and_proj();
    assert!(r.port_refresh_replayed_edit(), "still and due: a full redraw is asked for");
    r.port_draw_static(&*r.dc());
    assert_eq!(slot(&r, key).parts_unbuilt, 0, "the redraw captured the rest");
    assert_eq!(*drv.captured.borrow(), part_keys(key, &layout)[1..].to_vec());
    assert!(!drv.slots.borrow().contains(&key), "the single scene is dropped");
    set_port_static_scene_driver(None);
}

/// Behaviour: in live play, asking for a region redraw makes the next draw redraw the whole view (the saved frame is
/// no longer restored) while every retained scene keeps its state, so the city's scene is replayed, not captured
/// again; in a deterministic run nothing changes.
/// Why: the neighbouring cities are captured and replayed only inside the whole-view redraw, and a still camera
/// restores its saved frame: neighbours built after that frame stayed missing until the player zoomed.
#[test]
fn region_redraw_keeps_the_retained_scenes() {
    let r = Render3D::new();
    r.port_static_slots.borrow_mut().insert(7, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
    {
        let _det = framework::clock::deterministic_on_this_thread(true);
        r.backing_store_valid.set(true);
        r.port_redraw_whole_view();
        assert!(r.backing_store_valid.get() && !r.full_view_update.get(), "deterministic: untouched");
    }
    let _live = framework::clock::deterministic_on_this_thread(false);
    r.port_redraw_whole_view();
    assert!(!r.backing_store_valid.get(), "the saved frame is not restored");
    assert!(r.full_view_update.get(), "the whole view is redrawn");
    let slot = r.port_static_slot(7).unwrap();
    assert!(!slot.dirty && !slot.capture_failed, "the city's scene is replayed, not captured again");
}

/// Behaviour: every original city keeps map scale 1; a larger one takes the next whole factor of the original's
/// 4096 m side (a whole 16 x 16 region is 16384 m, factor 4).
#[test]
fn map_scale_factor_follows_the_city_side() {
    assert_eq!(city_map_scale_factor(1024.0, 1024.0), 1);
    assert_eq!(city_map_scale_factor(4096.0, 4096.0), 1);
    assert_eq!(city_map_scale_factor(4097.0, 16.0), 2);
    assert_eq!(city_map_scale_factor(10240.0, 6144.0), 3);
    assert_eq!(city_map_scale_factor(6144.0, 10240.0), 3);
    assert_eq!(city_map_scale_factor(16384.0, 16384.0), 4);
}

/// A renderer at the original's map scale with an empty grid, at the classic zoom 1 pitch.
fn renderer_at_scale_one() -> Rc<Render3D> {
    framework::clock::set_deterministic(false);
    let r = renderer_with_classic_view(1);
    r.st.borrow_mut().map_scale_factor = 1;
    r.st.borrow_mut().container_offset_x = FV_TO_CX_BASE;
    r.st.borrow_mut().container_offset_y = FV_TO_CY_BASE;
    *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
    set_pitch(&r, PITCH_Z1);
    r.full_view_update.set(true);
    r
}

/// Behaviour: the models of a city larger than the original's lie inside the quad grid once the renderer hears the
/// city's size, each listed under the quadrants of its own place; the models already listed move to their places in
/// the larger grid. Why: the grid and the container offsets hold a 4096 m city at scale 1; across a 16384 m city
/// the models projected past the grid's side, were squeezed onto its edge or not listed at all, and the views over
/// the rest of the city found nothing to draw. An original city afterwards gets the original's scale back.
#[test]
fn large_city_models_are_placed_inside_the_scaled_grid() {
    let models: Vec<_> = (0..8u16)
        .flat_map(|i| (0..8u16).map(move |j| model_at(f32::from(i) * 2300.0, f32::from(j) * 2300.0)))
        .collect();
    let original = renderer_at_scale_one();
    let unlisted = models.iter().filter(|m| !original.insert_model_impl(Some(m))).count();
    assert!(unlisted > 0, "at the original's scale some models of a 16 km city are not listed at all");

    let models: Vec<_> = (0..8u16)
        .flat_map(|i| (0..8u16).map(move |j| model_at(f32::from(i) * 2300.0, f32::from(j) * 2300.0)))
        .collect();
    let r = renderer_at_scale_one();
    // The corner within the original's size is listed before the renderer hears the city's size.
    let (early, late): (Vec<_>, Vec<_>) = models.iter().cloned().partition(|m| {
        let mut b = empty_bounds();
        m.get_world_bounds(&mut b);
        b.max.x < 4096.0 && b.max.z < 4096.0
    });
    for m in &early {
        assert!(r.insert_model_impl(Some(m)));
    }
    r.st.borrow_mut().initialized = true;
    r.fit_map_scale_to_city(16384.0, 16384.0);
    assert_eq!(r.st.rd(|s| s.map_scale_factor), 4);
    assert_eq!(r.st.rd(|s| s.quad_grid_width), 4.0 * 8192.0);
    for m in &late {
        assert!(r.insert_model_impl(Some(m)));
    }
    let container = |m: &Rc<dyn ModelInstanceInterface>| {
        let mut b = empty_bounds();
        m.get_world_bounds(&mut b);
        r.world_to_container_rect(&bbox_min(&b), &bbox_max(&b), 0)
    };
    let w = r.st.rd(|s| s.quad_grid_width);
    for c in models.iter().map(container) {
        assert!(c[0] > 0.5 && c[1] > 0.5 && c[2] < w - 0.5 && c[3] < w - 0.5, "{c:?} runs off the grid");
    }
    {
        let g = r.quad_grid.borrow();
        let g = g.as_ref().expect("grid");
        assert_eq!(g.element_count, 64);
        for (m, at) in models.iter().zip(placements(&models)) {
            let e = ::av_lib::quad_grid::GridElementBase::default();
            g.set_grid_rect_for_element(&rect_f(container(m)), &e);
            assert_eq!(at, [e.x1.get(), e.y1.get(), e.x2.get(), e.y2.get()]);
        }
    }

    r.fit_map_scale_to_city(4096.0, 4096.0);
    assert_eq!(r.st.rd(|s| s.map_scale_factor), 1);
    assert_eq!(r.st.rd(|s| (s.container_offset_x, s.container_offset_y)), (FV_TO_CX_BASE, FV_TO_CY_BASE));
    assert_eq!(r.st.rd(|s| s.quad_grid_width), 8192.0);
    r.st.borrow_mut().initialized = false;
}

// The late ground part of a split scene and the terrain culling its overlays read.

use av_terrain::overlay_manager::{Overlay, OverlayManager};
use av_terrain::terrain_view3_d::{
    TerrainGeometry, TerrainGeometryScope, TerrainView3D, TerrainView3DCom, set_terrain_size_with, with_view_statics,
};

/// The cells along each side of the test terrain: the 2048 m city of [`renderer_with_classic_view`].
const PROBE_CELLS: i32 = 128;
/// The overlays of an [`OverlayCullingProbe`]: one every 8 cells each way over the whole city.
const PROBE_OVERLAYS: usize = (PROBE_CELLS as usize / 8) * (PROBE_CELLS as usize / 8);

/// The terrain culling as an overlay manager reads it when it draws: the vertex rows and per-row
/// column spans it picks its overlays from, the rows its shadow and decal meshes are clipped to,
/// and how many of the probe's overlays that culling picks.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OverlayCulling {
    rows: (i32, i32),
    terrain_rows: (i32, i32),
    spans: Vec<(i32, i32)>,
    picked: usize,
}

impl OverlayCulling {
    /// Every vertex row of the city, each with every column: nothing on screen is cut off.
    fn covers_the_whole_city(&self) -> bool {
        let verts = PROBE_CELLS + 1;
        self.rows == (0, verts)
            && self.terrain_rows == (0, verts)
            && self.spans.iter().all(|&s| s == (0, verts))
            && self.picked == PROBE_OVERLAYS
    }
}

/// A list-2 view object standing for the terrain view's own pass: like it, every draw first brings
/// the view's culling up to the draw frustum in force.
struct TerrainPassProbe(Rc<TerrainView3DCom>);

impl Object for TerrainPassProbe {}

impl ViewObject3DInterface for TerrainPassProbe {
    fn update(&self, dc: &av_iface::DrawContext) -> bool {
        let dc: &::av_scene3d::draw_context::DrawContext = dc;
        self.0.view.borrow_mut().compute_draw_frustum_optimization_info(dc);
        true
    }
    fn pick(
        &self,
        _: &av_iface::Vector3,
        _: &av_iface::Vector3,
        _: Option<&av_iface::DrawContext>,
        _: Option<&mut [f32; 3]>,
    ) -> bool {
        false
    }
}

/// A list-3 view object standing for the terrain's overlay manager (shadows and decals): a real
/// manager holding [`PROBE_OVERLAYS`] shadow-sized overlays spread over the whole city, which
/// records at every draw the culling it would pick and clip them with.
struct OverlayCullingProbe {
    view: Rc<TerrainView3DCom>,
    overlays: Rc<OverlayManager>,
    seen: RefCell<Vec<OverlayCulling>>,
}

impl OverlayCullingProbe {
    fn new(view: Rc<TerrainView3DCom>) -> Self {
        let overlays = OverlayManager::new_render_only(PROBE_CELLS, PROBE_CELLS);
        {
            let mut s = overlays.st.borrow_mut();
            for z in (0..PROBE_CELLS).step_by(8) {
                for x in (0..PROBE_CELLS).step_by(8) {
                    let mut o = Overlay::new();
                    o.rect = GridRect { x1: x, y1: z, x2: x + 2, y2: z + 2 };
                    let id = s.overlays.add_slot(&o);
                    s.add_overlay(id);
                }
            }
        }
        OverlayCullingProbe { view, overlays, seen: RefCell::default() }
    }

    /// The culling the terrain view holds right now, as the manager reads it.
    fn read(&self) -> OverlayCulling {
        let v = self.view.view.borrow();
        let mut picked = Vec::new();
        self.overlays.sds_find_overlays_to_draw(&v, &mut picked);
        v.get_culling_info(|r0, r1, cs, ce| OverlayCulling {
            rows: (r0, r1),
            terrain_rows: (v.draw_rows.terrain_start, v.draw_rows.terrain_end),
            spans: (r0..r1).map(|r| (cs[r.wrap::<usize>()], ce[r.wrap::<usize>()])).collect(),
            picked: picked.len(),
        })
    }

    /// The culling of every draw since the last call.
    fn take_seen(&self) -> Vec<OverlayCulling> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }
}

impl Object for OverlayCullingProbe {}

impl ViewObject3DInterface for OverlayCullingProbe {
    fn update(&self, _: &av_iface::DrawContext) -> bool {
        let seen = self.read();
        self.seen.borrow_mut().push(seen);
        true
    }
    fn pick(
        &self,
        _: &av_iface::Vector3,
        _: &av_iface::Vector3,
        _: Option<&av_iface::DrawContext>,
        _: Option<&mut [f32; 3]>,
    ) -> bool {
        false
    }
}

/// Runs `test` with a [`PROBE_CELLS`]-square terrain installed as the open city's geometry; the
/// geometry installed before comes back afterwards. Takes the terrain vertices' turn first: the
/// vertex vectors are process-wide, so no other test may install or resize them meanwhile.
fn with_probe_terrain(test: impl FnOnce()) {
    let _vertices = crate::test_support::terrain_vertices_turn();
    let mut geom = TerrainGeometry::new();
    let _scope = TerrainGeometryScope::enter(&mut geom);
    with_view_statics(|s| set_terrain_size_with(s, PROBE_CELLS as u32, PROBE_CELLS as u32, || 0));
    test();
}

/// Gives `r`'s draw context a real terrain view over the probe terrain and its view utilities, and
/// puts a [`TerrainPassProbe`] in list 2 and an [`OverlayCullingProbe`] in list 3, as the terrain's
/// init does (without marking the retained scene stale).
fn add_overlay_probes(r: &Render3D) -> Rc<OverlayCullingProbe> {
    let view = TerrainView3DCom::wrap(Rc::new(RefCell::new(TerrainView3D::new())));
    r.dc().set_terrain(None, Some(view.clone() as Rc<dyn av_iface::TerrainViewInterface>));
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    *r.draw_context_s3d().view_utilities.borrow_mut() =
        Some(cell as Rc<dyn av_iface::s3dlib::draw_context::DrawViewUtilities>);
    let probe = Rc::new(OverlayCullingProbe::new(view.clone()));
    let terrain_pass: Rc<dyn ViewObject3DInterface> = Rc::new(TerrainPassProbe(view));
    Render3D::insert_into_view_object_list(&mut r.view_object_lists[2].borrow_mut(), &terrain_pass, 0);
    let overlays: Rc<dyn ViewObject3DInterface> = probe.clone();
    Render3D::insert_into_view_object_list(&mut r.view_object_lists[3].borrow_mut(), &overlays, 0);
    probe
}

/// Runs the terrain pass (list 2) as a Classic partial redraw of screen columns `x0..x1` of a
/// `width`-pixel viewport does (a pan strip, a dirty rectangle, a cleanup column): under a draw
/// frustum cut to that strip. The test camera looks down the city's diagonal (rotation 0), so a
/// screen column is a ground line along (1, 1) and screen x runs along (1, -1); the screen centre
/// is over (500, 500) and the whole width spans 2900 m, the city's diagonal.
fn classic_strip_redraw(r: &Render3D, width: i32, [x0, x1]: [i32; 2]) {
    let cell = r.view_utilities_obj.borrow().clone().unwrap();
    {
        let mut v = cell.borrow_mut();
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let at = |px: i32| {
            let s = (px - width / 2).to_f32_lossy() * 2900.0 / width.to_f32_lossy();
            [500.0 + s * k, 500.0 - s * k]
        };
        (v.draw_edge1_origin, v.draw_edge1_dir_x, v.draw_edge1_dir_z) = (at(x0), k, k);
        (v.draw_edge2_origin, v.draw_edge2_dir_x, v.draw_edge2_dir_z) = (at(x1), k, k);
        v.draw_plane_up = [0.0, 1.0, 0.0, 1.0e30];
        (v.draw_box_city_min.x, v.draw_box_city_min.y, v.draw_box_city_min.z) = (0.0, 0.0, 0.0);
        (v.draw_box_city_max.x, v.draw_box_city_max.y, v.draw_box_city_max.z) = (2048.0, 640.0, 2048.0);
    }
    let dc = r.dc();
    dc.set_draw_phase(0);
    r.update_view_object_list(&*dc, 2);
}

/// The screen strips a Classic camera redraws on its own as the view pans across a `width`-pixel
/// viewport: the left edge, the middle and the right edge.
fn pan_strips(width: i32) -> [[i32; 2]; 3] {
    [[0, 64], [width / 2 - 32, width / 2 + 32], [width - 64, width]]
}

/// The viewport widths the tests pan over: the original's 1024 x 768, laptop Retina panels
/// (logical and physical), a QHD monitor and an ultrawide one.
const PROBE_VIEWPORT_WIDTHS: [i32; 5] = [1024, 1512, 2560, 3024, 3440];

/// Behaviour: in live play, when the driver lost only the late ground part of a split scene, the
/// part captured again picks and clips its overlays (building and tree shadows, lot decals) over
/// the whole scene region, the same culling the two ground parts get when captured together,
/// whatever screen strip the Classic camera redrew last on any viewport width.
/// Why: the overlay manager picks and clips its overlays with the culling the terrain pass last
/// computed. In the original that pass always runs just before it under the same frustum; a late
/// ground part captured on its own skipped it, so the shadows were baked culled to the last pan or
/// dirty-rectangle strip: a sharp vertical screen line with no shadow on one side, or no shadows.
#[test]
fn a_late_ground_part_captured_alone_draws_overlays_over_the_whole_scene() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    with_probe_terrain(|| {
        for width in PROBE_VIEWPORT_WIDTHS {
            for strip in pan_strips(width) {
                let (r, drv, layout) = renderer_with_split_scene();
                let key = classic(1, 0);
                let probe = add_overlay_probes(&r);
                r.port_terrain_edit([10, 10, 20, 20], 0, Some([100.0, 0.0, 100.0, 110.0, 5.0, 110.0]));
                r.port_draw_static(&*r.dc());
                let together = probe.take_seen();
                assert_eq!(together.len(), 1, "the late ground part drew the overlays once");
                assert!(together[0].covers_the_whole_city(), "captured with the ground: {:?}", together[0]);

                classic_strip_redraw(&r, width, strip);
                assert!(!probe.read().covers_the_whole_city(), "{width} px, strip {strip:?}: the strip's culling");
                let late = port_scene_part_key(key, layout.parts() - 1, layout.tiles());
                drv.slots.borrow_mut().remove(&late);
                forget_calls(&drv);
                r.port_draw_static(&*r.dc());
                assert_eq!(*drv.captured.borrow(), vec![late], "only the lost late ground part");
                let alone = probe.take_seen();
                assert_eq!(alone, together, "{width} px, strip {strip:?}: as when captured with the ground");
                set_port_static_scene_driver(None);
            }
        }
    });
}

/// Behaviour: in live play, a split whose last step captures the late ground part without the
/// ground part (an earlier step captured that, then the Classic camera redrew a strip) still bakes
/// every overlay of the scene region into it.
/// Why: the split captures its parts a few per still draw; the late ground part of a large city is
/// usually captured steps after the ground part, with Classic partial redraws in between.
#[test]
fn a_split_step_capturing_the_late_ground_part_draws_overlays_over_the_whole_scene() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    with_probe_terrain(|| {
        for width in PROBE_VIEWPORT_WIDTHS {
            for strip in pan_strips(width) {
                let (r, drv, layout, unbuilt) = renderer_with_split_being_built();
                let key = classic(1, 0);
                let probe = add_overlay_probes(&r);
                classic_strip_redraw(&r, width, strip);
                probe.take_seen();
                r.port_draw_static(&*r.dc());
                let last_two = part_keys(key, &layout)[layout.parts() - 2..].to_vec();
                assert_eq!(*drv.captured.borrow(), last_two, "the last tile, then the late ground part");
                assert_eq!(slot(&r, key).parts_unbuilt & unbuilt, 0, "the split is done");
                let seen = probe.take_seen();
                assert_eq!(seen.len(), 1, "the late ground part drew the overlays once");
                assert!(seen[0].covers_the_whole_city(), "{width} px, strip {strip:?}: {:?}", seen[0]);
                set_port_static_scene_driver(None);
            }
        }
    });
}

/// Behaviour: in live play, a late ground part whose replay the driver refuses is drawn from the
/// grid that frame with every overlay of the scene region, whatever strip was redrawn last.
/// Why: drawn from the grid, the part takes the same overlay culling as when it is captured.
#[test]
fn a_refused_late_ground_part_drawn_from_the_grid_draws_overlays_over_the_whole_scene() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    with_probe_terrain(|| {
        for width in PROBE_VIEWPORT_WIDTHS {
            for strip in pan_strips(width) {
                let (r, drv, layout) = renderer_with_split_scene();
                let key = classic(1, 0);
                let probe = add_overlay_probes(&r);
                classic_strip_redraw(&r, width, strip);
                probe.take_seen();
                drv.refuse_replay.borrow_mut().insert(port_scene_part_key(key, layout.parts() - 1, layout.tiles()));
                move_camera(&r);
                r.port_draw_static(&*r.dc());
                assert!(drv.captured.borrow().is_empty(), "drawn from the grid, not captured");
                let seen = probe.take_seen();
                assert_eq!(seen.len(), 1, "the late ground part drew the overlays once");
                assert!(seen[0].covers_the_whole_city(), "{width} px, strip {strip:?}: {:?}", seen[0]);
                set_port_static_scene_driver(None);
            }
        }
    });
}

/// Behaviour: in a deterministic run (the original's 1024 x 768 Classic view, no retained scene), a
/// partial redraw of a screen strip draws its overlays with that strip's culling, exactly as the
/// original: the terrain pass runs first under the strip's frustum and the overlays follow it.
/// Why: `scenarios -- diff` must stay bit-exact; only the live-play retained scene draws overlays
/// with the scene region's culling.
#[test]
fn a_deterministic_classic_redraw_keeps_the_strips_overlay_culling() {
    with_probe_terrain(|| {
        let r = renderer_with_classic_view(1);
        *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
        let probe = add_overlay_probes(&r);
        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        for strip in pan_strips(1024) {
            classic_strip_redraw(&r, 1024, strip);
            let strip_culling = probe.read();
            let dc = r.dc();
            r.draw_static_with_objects(&*dc);
            assert_eq!(probe.take_seen(), vec![strip_culling], "strip {strip:?}: the strip's own culling");
        }
    });
}

// The tile parts of a split scene and the terrain culling their lot base textures read.

/// A static model standing for a lot base texture laid on the terrain (a parking lot or a lot's
/// concrete off a leveled lot): its draw is a terrain quad that the terrain view skips outside the
/// draw-frustum culling the terrain pass computed last, so it records that culling at every draw.
/// Its world box spans `[10, 20] x [0, 10] x [10, 20]`, the grid rectangle [`add_to_grid`] gives.
struct LotTextureProbe {
    data: Cell<*mut std::ffi::c_void>,
    terrain: Rc<OverlayCullingProbe>,
    seen: RefCell<Vec<OverlayCulling>>,
}

impl LotTextureProbe {
    /// The probe as a model, and the probe itself to read what it saw.
    fn new(terrain: Rc<OverlayCullingProbe>) -> (Rc<dyn ModelInstanceInterface>, Rc<Self>) {
        let p = Rc::new(LotTextureProbe { data: Cell::new(std::ptr::null_mut()), terrain, seen: RefCell::default() });
        (p.clone() as Rc<dyn ModelInstanceInterface>, p)
    }

    fn bounds() -> BoundingBox {
        let mut b = BoundingBox::default();
        (b.min.x, b.min.z) = (10.0, 10.0);
        (b.max.x, b.max.y, b.max.z) = (20.0, 10.0, 20.0);
        b
    }

    /// The culling of every draw since the last call.
    fn take_seen(&self) -> Vec<OverlayCulling> {
        std::mem::take(&mut *self.seen.borrow_mut())
    }
}

impl Object for LotTextureProbe {}

impl ModelInstanceInterface for LotTextureProbe {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        None
    }
    fn set_owner(&self, _: Option<&Rc<dyn Object>>) {}
    fn get_custom_data(&self) -> *mut std::ffi::c_void {
        self.data.get()
    }
    fn set_custom_data(&self, v: *mut std::ffi::c_void) {
        self.data.set(v);
    }
    fn get_bounds(&self, b: &mut BoundingBox) {
        *b = Self::bounds();
    }
    fn get_world_bounds(&self, b: &mut BoundingBox) {
        *b = Self::bounds();
    }
    fn get_transform(&self, _: &mut av_api::Transform) {}
    fn set_transform(&self, _: &av_api::Transform) {}
    fn pick(&self, _: &mut av_api::PickContext) -> bool {
        false
    }
    fn draw(&self, _: &av_api::DrawContext, _: bool) -> bool {
        let seen = self.terrain.read();
        self.seen.borrow_mut().push(seen);
        true
    }
    fn get_properties(&self) -> i32 {
        0
    }
    fn set_properties(&self, _: i32) {}
    fn get_draw_attributes(&self) -> [u32; 5] {
        [0; 5]
    }
    fn set_draw_attributes(&self, _: &mut av_api::DrawAttributeWords) {}
    fn get_sort_value(&self, v: &mut u32) {
        *v = 0;
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_api::ResModelInterface>> {
        None
    }
}

/// Inserts a [`LotTextureProbe`] into `r`'s split scene as a new static model (a lot just grown),
/// which marks only the tile part owning it stale; returns the probe and that part's index.
fn insert_lot_texture_probe(
    r: &Render3D,
    layout: &PortTileLayout,
    terrain: Rc<OverlayCullingProbe>,
) -> (Rc<LotTextureProbe>, usize) {
    let (model, probe) = LotTextureProbe::new(terrain);
    let ge = add_to_grid(r, &model, 0);
    r.full_view_update.set(true);
    queue(r, &ge, &model, 0);
    r.process_model_change_queue();
    r.full_view_update.set(false);
    r.port_flush_static_hits();
    let owner = 1 + layout.tile_of(15.0, 15.0);
    assert_eq!(slot(r, classic(1, 0)).parts_dirty, 1 << owner, "only the owning tile part is stale");
    (probe, owner)
}

/// Behaviour: in live play, a tile part of a split scene captured on its own draws its lot base
/// textures with the terrain culling of the whole scene region, whatever screen strip the Classic
/// camera redrew last on any viewport width.
/// Why: a lot base texture off a leveled lot (parking lots, concrete, the lot's ground) is drawn as
/// a terrain quad, which the terrain view skips outside the culling its terrain pass computed last.
/// In the original that pass always runs just before the static models under the same frustum; a
/// tile part captured alone skipped it, so its parking lots were baked culled to the last pan strip,
/// dirty rectangle or edit overlay: lots stood on bare grass until the part was captured again.
#[test]
fn a_tile_part_captured_alone_draws_its_lot_textures_over_the_whole_scene() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    with_probe_terrain(|| {
        for width in PROBE_VIEWPORT_WIDTHS {
            for strip in pan_strips(width) {
                let (r, drv, layout) = renderer_with_split_scene();
                let key = classic(1, 0);
                let terrain = add_overlay_probes(&r);
                let (probe, owner) = insert_lot_texture_probe(&r, &layout, terrain.clone());
                classic_strip_redraw(&r, width, strip);
                assert!(!terrain.read().covers_the_whole_city(), "{width} px, strip {strip:?}: the strip's culling");
                r.port_draw_static(&*r.dc());
                assert_eq!(*drv.captured.borrow(), vec![port_scene_part_key(key, owner, layout.tiles())]);
                let seen = probe.take_seen();
                assert_eq!(seen.len(), 1, "the tile part drew the lot texture once");
                assert!(seen[0].covers_the_whole_city(), "{width} px, strip {strip:?}: {:?}", seen[0]);
                set_port_static_scene_driver(None);
            }
        }
    });
}

/// Behaviour: in live play, a tile part whose replay the driver refuses is drawn from the grid that
/// frame with its lot base textures over the whole scene region, whatever strip was redrawn last.
/// Why: drawn from the grid, the part takes the same terrain culling as when it is captured, so its
/// parking lots never blink out for a frame.
#[test]
fn a_refused_tile_part_drawn_from_the_grid_draws_its_lot_textures_over_the_whole_scene() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    with_probe_terrain(|| {
        for width in PROBE_VIEWPORT_WIDTHS {
            for strip in pan_strips(width) {
                let (r, drv, layout) = renderer_with_split_scene();
                let key = classic(1, 0);
                let terrain = add_overlay_probes(&r);
                let (probe, owner) = insert_lot_texture_probe(&r, &layout, terrain.clone());
                // The tile part is captured with the probe in it, then refused at its next replay.
                r.port_draw_static(&*r.dc());
                probe.take_seen();
                forget_calls(&drv);
                classic_strip_redraw(&r, width, strip);
                drv.refuse_replay.borrow_mut().insert(port_scene_part_key(key, owner, layout.tiles()));
                move_camera(&r);
                r.port_draw_static(&*r.dc());
                assert!(drv.captured.borrow().is_empty(), "drawn from the grid, not captured");
                let seen = probe.take_seen();
                assert_eq!(seen.len(), 1, "the tile part drew the lot texture once");
                assert!(seen[0].covers_the_whole_city(), "{width} px, strip {strip:?}: {:?}", seen[0]);
                set_port_static_scene_driver(None);
            }
        }
    });
}

/// Behaviour: in live play, while the background loader keeps swapping models into a split scene
/// (the off-screen tail of a zoom's load), a still camera replays the stale parts and captures none
/// of them; once the stream has paused for [`PORT_STATIC_MINOR_COOLDOWN`] the stale parts are
/// captured once, and the settled view captures nothing more.
/// Why: a single scene's minor refresh already waits for the stream to pause, but the split one
/// waited only for its own last capture: every cooldown it captured again the tiles and ground
/// parts the stream had reached while models were still arriving (a whole-city tail at the closest
/// zoom takes minutes), so the parts were captured over and over on a still, paused city.
#[test]
fn a_split_scene_waits_for_the_zoom_swap_stream_to_pause_before_refreshing() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let owner = 1 + layout.tile_of(105.0, 105.0);
    for (i, x) in [100.0, 104.0, 108.0].into_iter().enumerate() {
        let m = model_at(x, 100.0);
        let ge = add_to_grid(&r, &m, 4);
        r.full_view_update.set(true);
        {
            let _swap = r.port_zoom_model_swap(1, 0);
            r.queue_model_change(&ge, &m, 0, ge.bounds.get());
        }
        r.process_model_change_queue();
        r.full_view_update.set(false);
        r.port_draw_static(&*r.dc());
        assert!(drv.captured.borrow().is_empty(), "swap {i}: the stream goes on, the parts are replayed");
        assert_eq!(*drv.batches.borrow(), vec![part_keys(key, &layout)], "swap {i}: one batch");
        assert_eq!(slot(&r, key).parts_dirty, 1 << owner, "swap {i}: the owning tile stays stale");
        forget_calls(&drv);
    }
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().last_swap = Some(long_ago());
    r.port_draw_static(&*r.dc());
    assert_eq!(*drv.captured.borrow(), vec![port_scene_part_key(key, owner, layout.tiles())], "the stream paused");
    assert_eq!(slot(&r, key).parts_dirty, 0);
    for _ in 0..3 {
        forget_calls(&drv);
        age(&r, key);
        r.port_draw_static(&*r.dc());
        assert!(drv.captured.borrow().is_empty(), "settled: nothing is captured again");
    }
    set_port_static_scene_driver(None);
}

/// Behaviour: the stale parts of a split scene are captured again in turn, each refresh starting
/// past the part captured last, so a tile whose models keep changing never keeps the other stale
/// parts (the late ground among them) from being captured again.
/// Why: a refresh captures stale parts while its time budget lasts (at least one). The night
/// lighting wave lights or darkens a few buildings every 200 ms, paused or not, and each one asks
/// for a redraw of its models; a refresh that always started from the first part captured that
/// busy tile every cooldown and left the parts after it showing the city as it was before.
#[test]
fn a_tile_that_keeps_changing_never_starves_the_other_stale_parts() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let (r, drv, layout) = renderer_with_split_scene();
    let key = classic(1, 0);
    let part = |x: f32, z: f32| 1 + layout.tile_of(x, z);
    let (busy, other, late) = (part(100.0, 100.0), part(1900.0, 1900.0), layout.parts() - 1);
    assert!(busy < other && other < late);
    let lit = model_at(100.0, 100.0);
    let ge = add_to_grid(&r, &lit, 8);
    r.port_static_slots.borrow_mut().get_mut(&key).unwrap().parts_dirty = (1 << other) | (1 << late);
    drv.capture_time.set(PORT_TILE_REFRESH_BUDGET);
    r.full_view_update.set(true);
    let mut captured = Vec::new();
    for _ in 0..3 {
        // A building of the busy tile lit or darkened: a redraw of its models.
        r.queue_model_change(&ge, &lit, 3, empty_bounds());
        r.process_model_change_queue();
        assert_ne!(slot(&r, key).parts_dirty & (1 << busy), 0, "the redraw makes its tile stale");
        age(&r, key);
        r.port_draw_static(&*r.dc());
        assert_eq!(drv.captured.borrow().len(), 1, "one part per refresh within the budget");
        captured.extend(drv.captured.borrow().iter().copied());
        forget_calls(&drv);
    }
    let key_of = |p: usize| port_scene_part_key(key, p, layout.tiles());
    assert_eq!(captured, vec![key_of(busy), key_of(other), key_of(late)], "each stale part in turn");
    set_port_static_scene_driver(None);
}

/// The region screen's renderer, which has no city, against the retained static scene.
mod region_screen;
