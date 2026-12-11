//! The dynamic view draw (phase 4) walks only the elements each quadrant lists as dynamic or overlay. It must draw
//! exactly what the original full scan of every quadrant draws (the same models, in the same order, in the same
//! passes, the overlays last) and leave the quadrant flags as it leaves them, through every kind of change the grid
//! and its elements go through between frames.
use super::*;
use ::av_lib::quad_grid::{GridElementRef, QuadGrid};

/// One `DrawModel` call: the model's address, the overlay argument and the pass it was drawn in.
type Draw = (usize, bool, u32);

/// A draw context that records the model draws and keeps the pass counter; every model answers 0 (drawn).
#[derive(Default)]
struct DrawRecorder {
    draws: RefCell<Vec<Draw>>,
    pass: Cell<u32>,
    depth_offsets: RefCell<Vec<i32>>,
}

impl RenderDrawContext for DrawRecorder {
    fn zoom(&self) -> i32 {
        1
    }
    fn set_highlight_color(&self, _: u32, _: &[f32; 4]) {}
    fn set_lighting(&self, _: bool) {}
    fn set_camera(&self, _: Option<&Rc<dyn RenderCamera>>) {}
    fn set_model_view_transform_changed(&self) {}
    fn enable_color_mask_flag(&self, _: bool) {}
    fn enable_depth_mask_flag(&self, _: bool) {}
    fn enable_depth_test_flag(&self, _: bool) {}
    fn enable_texture_state_flag(&self, _: bool, _: i32) {}
    fn set_depth_func(&self, _: i32) {}
    fn draw_prims(&self, _: u32, _: u32, _: u32, _: &[u8]) {}
    fn set_texture(&self, _: u32, _: i32) {}
    fn set_view_update_reason(&self, _: i32) {}
    fn set_zoom_and_rotation_fields(&self, _: i32, _: i32) {}
    fn set_draw_phase(&self, _: i32) {}
    fn pass(&self) -> u32 {
        self.pass.get()
    }
    fn set_pass(&self, p: u32) {
        self.pass.set(p);
    }
    fn set_default_render_state_unilaterally(&self) {}
    fn set_fog(&self, _: bool, _: Option<&[f32; 4]>, _: f32, _: f32) {}
    fn get_lighting(&self) -> bool {
        true
    }
    fn enable_blend_state_flag(&self, _: bool) {}
    fn enable_alpha_test_flag(&self, _: bool) {}
    fn set_tex_env_mode(&self, _: i32, _: i32) {}
    fn set_tex_filtering(&self, _: i32, _: i32, _: i32) {}
    fn set_tex_wrap_modes(&self, _: i32, _: i32, _: i32) {}
    fn set_depth_offset(&self, o: i32) {
        self.depth_offsets.borrow_mut().push(o);
    }
    fn set_terrain(&self, _: Option<Rc<dyn TerrainInterface>>, _: Option<Rc<dyn TerrainViewInterface>>) {}
    fn draw_model(&self, m: &Rc<dyn ModelInstanceInterface>, overlay: bool) -> i32 {
        self.draws.borrow_mut().push((Rc::as_ptr(m).cast::<()>() as usize, overlay, self.pass.get()));
        0
    }
    fn update_view_object(&self, _: &Rc<dyn ViewObject3DInterface>) {}
}

/// A fixed view whose viewport z grows along x and z, so the sort keys spread the models.
struct SlantedView;

impl RenderViewUtilities for SlantedView {
    fn ray_intersects_ground_plane(&self, _: &[f32; 3], _: &[f32; 3], _: &mut [f32; 3]) -> bool {
        false
    }
    fn view_center_xz(&self) -> (f32, f32) {
        (512.0, 512.0)
    }
    fn rotation(&self) -> i32 {
        0
    }
    fn project_point_to_fixed_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_bounding_box_to_viewport_rectangle(
        &self,
        _: &[f32; 3],
        _: &[f32; 3],
        _: &mut [i32; 2],
        _: &mut [i32; 2],
    ) {
    }
    fn build_draw_frustum_data_from_viewport_rect(&self, _: &[i32; 2], _: &[i32; 2]) {}
    fn project_point_from_viewport_coordinates_to_fixed_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_z(&self, p: &[f32; 3]) -> f32 {
        p[0] * 0.000_3 + p[1] * 0.000_1 + p[2] * 0.000_7
    }
    fn viewport_size(&self) -> [i32; 2] {
        [64, 48]
    }
    fn draw_frustum_viewport_rect(&self) -> [i32; 4] {
        [0, 0, 64, 48]
    }
    fn set_city_size(&self, _: f32, _: f32) {}
    fn zoom(&self) -> i32 {
        1
    }
    fn visible_terrain_metrics(&self) -> [f32; 8] {
        [0.0; 8]
    }
    fn set_visible_terrain_metrics(&self, _: [f32; 8]) {}
    fn project_point_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn clip_world_position_to_city_position(&self, _: &mut [f32; 3]) {}
}

/// A model with fixed world bounds and sort value.
struct SortModel {
    data: Cell<*mut std::ffi::c_void>,
    bounds: BoundingBox,
    sort_value: u32,
}

impl Object for SortModel {}

impl ModelInstanceInterface for SortModel {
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
        *v = self.sort_value;
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_api::ResModelInterface>> {
        None
    }
}

/// A small linear congruential generator: the same scene and changes on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// A renderer over the recorder and the slanted view, with a 256 x 256 quad grid of 32-unit quadrants and a view
/// rectangle covering quadrants 0..=19 on both axes (so elements outside it are not drawn).
fn scene() -> (Rc<Render3D>, Rc<DrawRecorder>) {
    let r = Render3D::new();
    let dc = Rc::new(DrawRecorder::default());
    *r.draw_context.borrow_mut() = Some(dc.clone() as Rc<dyn RenderDrawContext>);
    *r.view_utilities.borrow_mut() = Some(Rc::new(SlantedView) as Rc<dyn RenderViewUtilities>);
    r.st.borrow_mut().quad_grid_width = 8192.0;
    *r.quad_grid.borrow_mut() = Some(QuadGrid::new(8192.0, 32.0));
    r.view_frustum_rect.set([16.0, 16.0, 624.0, 624.0]);
    r.view_frustum_rect_valid.set(1);
    (r, dc)
}

/// Flags of a new element: static, dynamic, static overlay or dynamic overlay, sometimes with flag 1 or 0x100 (the
/// back-to-front lists) and the insertion flag 4.
fn random_flags(rng: &mut Lcg) -> u16 {
    const CLASS: [u16; 5] = [8, 8, 0, 0x88, 0x80];
    const LIST: [u16; 4] = [0, 0, 1, 0x100];
    CLASS[rng.below(5) as usize] | LIST[rng.below(4) as usize] | 4
}

/// A grid rectangle of one to three quadrants per side, partly outside the view rectangle at times.
fn random_rect(rng: &mut Lcg) -> GridRect<f32> {
    let x1 = rng.below(24) as f32 * 32.0;
    let y1 = rng.below(24) as f32 * 32.0;
    let (w, h) = (rng.below(3) as f32 * 32.0, rng.below(3) as f32 * 32.0);
    GridRect { x1, y1, x2: x1 + w, y2: y1 + h }
}

fn add_element(r: &Render3D, rng: &mut Lcg) -> Rc<GridElement3DData> {
    let mut b = BoundingBox::default();
    b.min.x = rng.below(600) as f32;
    b.min.z = rng.below(600) as f32;
    b.max.x = b.min.x + 1.0 + rng.below(40) as f32;
    b.max.y = 1.0 + rng.below(30) as f32;
    b.max.z = b.min.z + 1.0 + rng.below(40) as f32;
    let m: Rc<dyn ModelInstanceInterface> =
        Rc::new(SortModel { data: Cell::new(std::ptr::null_mut()), bounds: b, sort_value: rng.below(4) * 0x1_0001 });
    let ge = Rc::new(GridElement3DData {
        base: ::av_lib::quad_grid::GridElementBase::default(),
        model: RefCell::new(Some(m.clone())),
        bounds: Cell::new(b),
    });
    m.set_custom_data(Rc::as_ptr(&ge) as *mut std::ffi::c_void);
    ge.set_fa(random_flags(rng));
    let mut g = r.quad_grid.borrow_mut();
    let g = g.as_mut().unwrap();
    g.set_grid_rect_for_element(&random_rect(rng), &ge.base);
    let er: GridElementRef = ge.clone();
    assert!(g.add_element(&er, grid_add_flags(ge.fa())));
    ge
}

/// The original phase 4, scanning every element of every visible quadrant whose flag 1 is set: the reference the
/// draw is held to. Draws through the renderer's context and updates the quadrant flags, as the draw does.
fn full_scan_draw(r: &Render3D) {
    let dc = r.dc();
    let rect = r.port_dynamic_view_rect();
    let z = compute_viewport_z_projection(&*r.vu());
    let mut lists = [SortList::default(), SortList::default(), SortList::default()];
    let mut overlays: Vec<GridElementRef> = Vec::new();
    {
        let mut g = r.quad_grid.borrow_mut();
        let g = g.as_mut().unwrap();
        let (mut x0, mut y0, mut x1, mut y1) = (0, 0, 0, 0);
        g.get_quadrant_bounds_of_screen_rect(&rect_f(rect), &mut x0, &mut y0, &mut x1, &mut y1);
        for x in x0..=x1 {
            for y in y0..=y1 {
                let q = &mut g.quadrants[x.wrap::<usize>()][y.wrap::<usize>()];
                if !q.elements().is_empty() && q.flags & 1 != 0 {
                    let mut quad_flags = q.flags & 0xfffe;
                    for e in q.elements() {
                        let ge = e.grid_element();
                        let fa = ge.flags();
                        if fa & 8 != 0 && fa & 0x80 == 0 {
                            continue;
                        }
                        if first_in_range(x, y, x0, y0, ge) {
                            let d = grid_data(e).unwrap();
                            if fa & 8 == 0 {
                                let model = d.model().unwrap();
                                let key = model_sort_key(&d.bounds(), &z);
                                if fa & 1 != 0 {
                                    lists[2].push(model, key);
                                } else if fa & 0x100 != 0 {
                                    lists[1].push(model, key);
                                } else {
                                    let mut p = 0u32;
                                    model.get_sort_value(&mut p);
                                    lists[0].push(model, add_sort_value(key, p));
                                }
                            }
                            if ge.flags() & 0x80 != 0 {
                                overlays.push(e.clone());
                            }
                        }
                        quad_flags |= 1;
                    }
                    q.flags = quad_flags;
                }
            }
        }
    }
    crate::model_sort::sort_back_to_front(&mut lists[2].elements);
    crate::model_sort::sort_back_to_front(&mut lists[1].elements);
    crate::model_sort::sort_front_to_back(&mut lists[0].elements);
    dc.set_pass(0);
    for list in &mut lists {
        if !list.elements.is_empty() && r.draw_sort_list_passes(&*dc, list) {
            break;
        }
    }
    if overlays.is_empty() {
        return;
    }
    dc.set_pass(0);
    dc.set_depth_offset(4);
    for d in &overlays {
        dc.draw_model(&grid_data(d).unwrap().model().unwrap(), true);
    }
    dc.set_depth_offset(0);
}

fn quadrant_flags(r: &Render3D) -> Vec<u16> {
    r.quad_grid.borrow().as_ref().unwrap().quadrants.iter().flatten().map(|q| q.flags).collect()
}

fn set_quadrant_flags(r: &Render3D, flags: &[u16]) {
    let mut g = r.quad_grid.borrow_mut();
    for (q, &f) in g.as_mut().unwrap().quadrants.iter_mut().flatten().zip(flags) {
        q.flags = f;
    }
}

/// Runs the reference and the draw from the same grid state and checks they draw the same and leave the same flags.
fn assert_same_as_full_scan(r: &Render3D, dc: &DrawRecorder, round: usize) {
    let before = quadrant_flags(r);
    dc.draws.borrow_mut().clear();
    dc.depth_offsets.borrow_mut().clear();
    full_scan_draw(r);
    let want = (dc.draws.take(), dc.depth_offsets.take(), quadrant_flags(r));
    set_quadrant_flags(r, &before);
    r.draw_dynamic_view();
    let got = (dc.draws.take(), dc.depth_offsets.take(), quadrant_flags(r));
    assert!(!want.0.is_empty() || round > 0, "the scene draws something");
    assert_eq!(got.0, want.0, "draw sequence, round {round}");
    assert_eq!(got.1, want.1, "depth offsets, round {round}");
    assert!(got.2 == want.2, "quadrant flags, round {round}");
}

/// Behaviour: phase 4 draws the same models in the same order and passes, then the same overlays, and leaves the
/// same quadrant flags as the full scan, frame after frame, while elements are added, removed and moved, and flip
/// between static and dynamic and in and out of the overlay flag (with the quadrant flag 1 set again, as model
/// changes 1 and 5 do).
/// Why: the original scans every element of each visible quadrant with flag 1 and skips the backing-store ones; the
/// walk now skips them without reading them, and nothing it draws may change.
#[test]
fn dynamic_view_draws_what_the_full_scan_draws() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let (r, dc) = scene();
    let mut rng = Lcg(0xd1a);
    let mut live: Vec<Rc<GridElement3DData>> = (0..600).map(|_| add_element(&r, &mut rng)).collect();
    for round in 0..60 {
        assert_same_as_full_scan(&r, &dc, round);
        for _ in 0..rng.below(40) {
            let i = rng.below(live.len() as u32) as usize;
            let ge = live[i].clone();
            match rng.below(6) {
                0 => {
                    // Model changes 0 and 1 move it in or out of the backing store.
                    ge.set_fa(ge.fa() ^ 8);
                }
                1 => {
                    // Model change 1 sets or clears the overlay flag; setting it marks the quadrants.
                    if ge.fa() & 0x80 == 0 {
                        ge.set_fa(ge.fa() | 0x80);
                        r.quad_grid.borrow_mut().as_mut().unwrap().set_quadrant_flags_for_element(&ge.base, 1);
                    } else {
                        ge.set_fa(ge.fa() & 0xff7f);
                    }
                }
                2 => {
                    // Model change 5 re-evaluates the flags and marks the quadrants when it leaves the backing store.
                    ge.set_fa(random_flags(&mut rng));
                    r.quad_grid.borrow_mut().as_mut().unwrap().set_quadrant_flags_for_element(&ge.base, 1);
                }
                3 => {
                    let er: GridElementRef = ge.clone();
                    let rect = random_rect(&mut rng);
                    let flags = grid_add_flags(ge.fa());
                    assert!(r.quad_grid.borrow_mut().as_mut().unwrap().move_element(&er, &rect, flags));
                }
                4 => {
                    let er: GridElementRef = ge.clone();
                    assert!(r.quad_grid.borrow_mut().as_mut().unwrap().remove_element(&er));
                    live.swap_remove(i);
                }
                _ => live.push(add_element(&r, &mut rng)),
            }
        }
    }
    // A backing-store re-evaluation flips flag 8 on many elements at once.
    for ge in &live {
        ge.set_fa(ge.fa() ^ 8);
    }
    for q in r.quad_grid.borrow_mut().as_mut().unwrap().quadrants.iter_mut().flatten() {
        q.flags |= 1;
    }
    assert_same_as_full_scan(&r, &dc, usize::MAX);
}

/// Behaviour: the draw keeps no reference to any model or element once it returns, whether or not it drew overlays.
/// Why: its lists now keep their storage between frames; a model the city drops must still be freed at once.
#[test]
fn dynamic_view_keeps_no_reference_after_the_draw() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let (r, _dc) = scene();
    let mut rng = Lcg(7);
    let live: Vec<Rc<GridElement3DData>> = (0..200).map(|_| add_element(&r, &mut rng)).collect();
    let counts = |live: &[Rc<GridElement3DData>]| -> Vec<(usize, usize)> {
        live.iter().map(|ge| (Rc::strong_count(ge), ge.model.borrow().as_ref().map_or(0, Rc::strong_count))).collect()
    };
    let before = counts(&live);
    r.draw_dynamic_view();
    assert_eq!(counts(&live), before, "with overlays");
    for ge in &live {
        ge.set_fa(ge.fa() & 0xff7f);
    }
    r.draw_dynamic_view();
    assert_eq!(counts(&live), before, "without overlays");
}
