//! Behaviour of the water-ripple effect: bounding boxes, the spline ribbon, ripple preparation and
//! animation, terrain-edit bookkeeping and drawing.
use super::*;
use av_testkit::api::{FakeTerrainInterface, FakeTerrainMapInterface};
use framework::Object;
use framework::message2::StandardMessage;
use std::cell::Cell;

/// Sea level the fake terrain reports.
const SEA: f32 = 7.5;

/// A terrain that answers the sea level and a water-vertex count.
struct SeaTerrain {
    water_vertices: Cell<i32>,
}
impl Object for SeaTerrain {}
impl FakeTerrainMapInterface for SeaTerrain {
    fn get_sea_level(&self) -> f32 {
        SEA
    }
}
impl FakeTerrainInterface for SeaTerrain {
    fn number_of_water_vertices(&self) -> i32 {
        self.water_vertices.get()
    }
}

/// What a fake draw context saw.
struct DrawLog {
    visible: bool,
    textures: Vec<(i32, i32)>,
    prims: Vec<(u32, u32, u32, usize)>,
}
impl RippleDrawContext for DrawLog {
    fn is_bounding_box_in_view_frustum(&self, _min: &[f32; 3], _max: &[f32; 3]) -> bool {
        self.visible
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        self.textures.push((texture, stage));
    }
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, vertices: &[RippleVertex]) -> bool {
        self.prims.push((prim, format, count, vertices.len()));
        true
    }
}

fn draw_log(visible: bool) -> DrawLog {
    DrawLog { visible, textures: Vec::new(), prims: Vec::new() }
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

fn vtx(x: f32, z: f32) -> RippleVertex {
    RippleVertex { x, z, color: [0, 0, 0, 255], ..RippleVertex::default() }
}

/// The tuning tables, the generator and the render state are the process's (the original's file
/// statics): every test that sets or reads them takes this turn for its whole run, or a test running
/// beside it changes them under it.
fn tuning_turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A ripple object ([`ripple`]) with the turn on the shared tuning, held until the test ends.
struct Rig {
    s: Rc<WaterRippleEffect>,
    _turn: MutexGuard<'static, ()>,
}

impl std::ops::Deref for Rig {
    type Target = WaterRippleEffect;
    fn deref(&self) -> &WaterRippleEffect {
        &self.s
    }
}

/// Resets every shared tuning table to a one-zoom-level set and seeds the generator.
fn reset_tuning() {
    *lock(&K_WATER_SIDE_RIBBON_WIDTH) = vec![3.0];
    *lock(&K_LAND_SIDE_RIBBON_WIDTH) = vec![2.0];
    *lock(&K_WATER_SIDE_RIBBON_WIDTH_VARIATION) = vec![0.5];
    *lock(&K_WATER_VERTEX_ALPHA) = vec![100];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![50];
    K_ALPHA_INCREMENT_STEPS.store(5, Ordering::Relaxed);
    K_MIN_MICRO_SECS_PER_FRAME.store(700, Ordering::Relaxed);
    K_MAX_MICRO_SECS_PER_FRAME.store(700, Ordering::Relaxed);
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(850, Ordering::Relaxed);
    K_MIN_SHORE_SIZE_FOR_PLACEMENT.store(10, Ordering::Relaxed);
    *lock(&RAND_GEN) = Some(Random::new(1234));
}

/// A ripple object on a sea-level-7.5 terrain with a four-frame binding.
fn ripple() -> Rig {
    let turn = tuning_turn();
    reset_tuning();
    let r = WaterRippleEffect::new();
    let t: Rc<dyn TerrainInterface> = Rc::new(SeaTerrain { water_vertices: Cell::new(0) });
    *r.terrain.borrow_mut() = Some(t);
    *r.binding.borrow_mut() = Some(Rc::new(TextureBindingRef::standalone(vec![100, 200, 300, 400])));
    Rig { s: r, _turn: turn }
}

fn with_vertices(vs: Vec<RippleVertex>) -> TRipple {
    TRipple { vertices: vs, ..TRipple::default() }
}

fn line_points(horizontal: bool, count: usize) -> TShore {
    let mut s = TShore::default();
    for i in 0..count {
        let v = f32::from(u16::try_from(i).unwrap()) * 16.0;
        s.points.push(if horizontal { GridPoint { x: v, y: 0.0 } } else { GridPoint { x: 0.0, y: v } });
    }
    s
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn edit_msg(x1: u32, y1: u32, x2: u32, y2: u32) -> Rc<StandardMessage> {
    let m = StandardMessage::new();
    m.set_data(1, u64::from((x1 << 16) | x2));
    m.set_data(2, u64::from((y1 << 16) | y2));
    m
}

fn alphas(r: &TRipple) -> Vec<u8> {
    r.vertices.iter().map(|v| v.color[3]).collect()
}

fn set_alpha_params(s: &WaterRippleEffect) {
    let mut st = s.st.borrow_mut();
    st.water_alpha_start = 10;
    st.land_alpha_start = 5;
    st.water_alpha_step = 20;
    st.land_alpha_step = 10;
}

// ---------------------------------------------------------------- constructor and setup

/// Behaviour: a new effect has no shores, is not initialized, is not marked for rebuild and its edit accumulator is empty.
/// Why: the constructor zeroes the state and sets the edit rectangle to the empty sentinel so a union with any edit yields that edit.
#[test]
fn new_effect_starts_clean() {
    let s = WaterRippleEffect::new();
    let st = s.st.borrow();
    assert!(!st.initialized);
    assert!(st.shores.is_empty());
    assert!(!st.dirty);
    assert_eq!(st.edit_area, 0);
    assert_eq!(st.elapsed_time, 0);
    assert_eq!(st.edit_rect, rect(i32::MAX, i32::MAX, i32::MIN, i32::MIN));
}

/// Behaviour: the global initializer zeroes the packed render state, empties the tuning vectors and creates the generator.
/// Why: the original's static initializer clears the render state words, constructs the random generator and leaves the vectors empty.
#[test]
fn global_init_resets_statics() {
    let _turn = tuning_turn();
    *lock(&PACKED_RENDER_STATE) = [1, 2];
    *lock(&K_QUAD_WIDTH) = vec![1.0];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![9];
    *lock(&RAND_GEN) = None;
    global_init();
    assert_eq!(*lock(&PACKED_RENDER_STATE), [0, 0]);
    assert!(lock(&K_QUAD_WIDTH).is_empty());
    assert!(lock(&K_LAND_VERTEX_ALPHA).is_empty());
    assert!(lock(&RAND_GEN).is_some());
}

/// Behaviour: the two sentinel rectangles have the documented corners.
/// Why: "no intersection" uses all-maximum coordinates so no query touches it; "empty" has minimum above maximum so a union adopts the other rectangle.
#[test]
fn sentinel_rectangles() {
    assert_eq!(K_NON_INTX_RECT, rect(i32::MAX, i32::MAX, i32::MAX, i32::MAX));
    assert_eq!(K_EMPTY_INT_RECT, rect(i32::MAX, i32::MAX, i32::MIN, i32::MIN));
}

// ---------------------------------------------------------------- bounding rectangles

/// Behaviour: a ripple's cell rectangle rounds the minimum down and the maximum up after dividing by 16, and its box is scaled back by 16 at sea level.
/// Why: the ripple covers every terrain cell its vertices touch; the box is used for the frustum test at the water's height.
#[test]
fn ripple_bounds_round_outward() {
    let s = ripple();
    let mut r = with_vertices(vec![vtx(20.0, 5.0), vtx(40.0, 17.0), vtx(100.0, 30.0)]);
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.rects, vec![rect(1, 0, 7, 2)]);
    assert_eq!(r.bound_rect, rect(1, 0, 7, 2));
    assert_eq!(r.bbox_min, [16.0, SEA, 0.0]);
    assert_eq!(r.bbox_max, [112.0, SEA, 32.0]);
}

/// Behaviour: coordinates that are exact multiples of 16 do not grow the rectangle.
/// Why: a vertex exactly on a cell corner lies in that cell column only, so floor and ceiling agree.
#[test]
fn ripple_bounds_exact_multiples() {
    let s = ripple();
    let mut r = with_vertices(vec![vtx(32.0, 48.0)]);
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.bound_rect, rect(2, 3, 2, 3));
    assert_eq!(r.bbox_min, [32.0, SEA, 48.0]);
    assert_eq!(r.bbox_max, [32.0, SEA, 48.0]);
}

/// Behaviour: a vertex slightly left of the map edge gives a rectangle that starts at cell -1.
/// Why: rounding is toward negative infinity for the minimum, so negative coordinates are not truncated toward zero.
#[test]
fn ripple_bounds_negative_coordinates() {
    let s = ripple();
    let mut r = with_vertices(vec![vtx(-8.0, 0.0)]);
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.bound_rect, rect(-1, 0, 0, 0));
}

/// Behaviour: a ripple gets one rectangle per 20 vertices, the last one covering the remainder.
/// Why: the rectangles let edits skip the ripple's far parts, so each group of 20 strip vertices has its own box.
#[test]
fn ripple_bounds_one_rect_per_twenty_vertices() {
    let s = ripple();
    let vs: Vec<RippleVertex> = (0..45u16).map(|i| vtx(f32::from(i) * 16.0, 0.0)).collect();
    let mut r = with_vertices(vs);
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.rects, vec![rect(0, 0, 19, 0), rect(20, 0, 39, 0), rect(40, 0, 44, 0)]);
    assert_eq!(r.bound_rect, rect(0, 0, 44, 0));
}

/// Behaviour: exactly 20 vertices make one rectangle and 21 make two.
/// Why: the count is the vertex count divided by 20 rounded up.
#[test]
fn ripple_bounds_group_boundary() {
    let s = ripple();
    let mk = |n: u16| with_vertices((0..n).map(|i| vtx(f32::from(i) * 16.0, 0.0)).collect());
    let mut a = mk(20);
    s.compute_bound_rects_for_ripple(&mut a);
    assert_eq!(a.rects.len(), 1);
    let mut b = mk(21);
    s.compute_bound_rects_for_ripple(&mut b);
    assert_eq!(b.rects.len(), 2);
}

/// Behaviour: recomputing a ripple's bounds discards the previous rectangles.
/// Why: the computation restarts from the empty rectangle and resizes the list, so a shrunk ripple loses its old extent.
#[test]
fn ripple_bounds_recompute_replaces_old() {
    let s = ripple();
    let mut r = with_vertices(vec![vtx(0.0, 0.0), vtx(160.0, 160.0)]);
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.bound_rect, rect(0, 0, 10, 10));
    r.vertices = vec![vtx(16.0, 16.0)];
    s.compute_bound_rects_for_ripple(&mut r);
    assert_eq!(r.bound_rect, rect(1, 1, 1, 1));
    assert_eq!(r.rects.len(), 1);
}

/// Behaviour: a shore without ripples gets the "never intersects" rectangle and a box at sea level.
/// Why: the original copies the no-intersection rectangle for an empty ripple list so queries skip it.
#[test]
fn shore_without_ripples_never_intersects() {
    let s = ripple();
    s.st.borrow_mut().shores.push(TShore::default());
    s.compute_bound_rects();
    let st = s.st.borrow();
    assert_eq!(st.shores[0].rect, K_NON_INTX_RECT);
    assert_eq!(st.shores[0].bbox_min[1], SEA);
    assert_eq!(st.shores[0].bbox_max[1], SEA);
}

/// Behaviour: a shore's rectangle is the union of its ripples' rectangles and its box follows it.
/// Why: the shore rectangle is the coarse filter used before looking at single ripples.
#[test]
fn shore_bounds_union_of_ripples() {
    let s = ripple();
    let a = with_vertices(vec![vtx(16.0, 16.0)]);
    let b = with_vertices(vec![vtx(160.0, 64.0)]);
    s.st.borrow_mut().shores.push(TShore { ripples: vec![a, b], ..TShore::default() });
    s.compute_bound_rects();
    let st = s.st.borrow();
    assert_eq!(st.shores[0].rect, rect(1, 1, 10, 4));
    assert_eq!(st.shores[0].bbox_min, [16.0, SEA, 16.0]);
    assert_eq!(st.shores[0].bbox_max, [160.0, SEA, 64.0]);
    assert_eq!(st.shores[0].ripples[1].bound_rect, rect(10, 4, 10, 4));
}

/// Behaviour: every shore is handled independently.
/// Why: the loop walks the whole shore list, giving empty shores the sentinel and others their union.
#[test]
fn bounds_cover_all_shores() {
    let s = ripple();
    s.st.borrow_mut().shores.push(TShore::default());
    s.st.borrow_mut().shores.push(TShore { ripples: vec![with_vertices(vec![vtx(32.0, 32.0)])], ..TShore::default() });
    s.compute_bound_rects();
    let st = s.st.borrow();
    assert_eq!(st.shores[0].rect, K_NON_INTX_RECT);
    assert_eq!(st.shores[1].rect, rect(2, 2, 2, 2));
}

// ---------------------------------------------------------------- spline ribbon

/// Behaviour: along a horizontal shore the water vertex sits one ribbon width on one side and the land vertex on the other.
/// Why: the offset is perpendicular to the spline's normalized derivative; at the start of the spline over points 0, 16, 32, 48 the curve is at x = 16 heading along +x, and with phase 0 the sine term is zero.
#[test]
fn spline_horizontal_offsets() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.width_variation = 0.5;
        st.phase = 0.0;
    }
    let shore = line_points(true, 4);
    s.compute_spline_points(&shore, 0, 0.0);
    let (w, l) = {
        let st = s.st.borrow();
        (st.water_vertex, st.land_vertex)
    };
    assert!(near(w.x, 16.0) && near(w.z, -3.0));
    assert!(near(l.x, 16.0) && near(l.z, 2.0));
}

/// Behaviour: along a vertical shore the offsets go along x instead.
/// Why: the perpendicular of a +z tangent points along x; the water side takes +width and the land side -width.
#[test]
fn spline_vertical_offsets() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.width_variation = 0.5;
        st.phase = 0.0;
    }
    let shore = line_points(false, 4);
    s.compute_spline_points(&shore, 0, 0.0);
    let (w, l) = {
        let st = s.st.borrow();
        (st.water_vertex, st.land_vertex)
    };
    assert!(near(w.x, 3.0) && near(w.z, 16.0));
    assert!(near(l.x, -2.0) && near(l.z, 16.0));
}

/// Behaviour: each evaluation advances the phase by 0.1 and the next width follows the sine of the new phase.
/// Why: the water-side width wobbles as width + sin(phase) * variation, with the phase stepping per point.
#[test]
fn spline_phase_advances_and_modulates_width() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.width_variation = 0.5;
        st.phase = 0.0;
    }
    let shore = line_points(true, 4);
    s.compute_spline_points(&shore, 0, 0.0);
    assert!(near(s.st.borrow().phase, 0.1));
    s.compute_spline_points(&shore, 0, 0.0);
    let expected = -(3.0 + 0.5 * 0.1f32.sin());
    assert!(near(s.st.borrow().water_vertex.z, expected));
    assert!(near(s.st.borrow().phase, 0.2));
}

/// Behaviour: the land side width does not wobble.
/// Why: only the water side adds the sine variation.
#[test]
fn spline_land_width_constant() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.width_variation = 0.9;
        st.phase = 1.0;
    }
    let shore = line_points(true, 4);
    s.compute_spline_points(&shore, 0, 0.0);
    assert!(near(s.st.borrow().land_vertex.z, 2.0));
}

/// Behaviour: the curve at parameter 0 of a window starting at point `i` is a sixth of the sum of the first point, four times the second and the third.
/// Why: this is the uniform cubic B-spline basis; on equally spaced collinear points it lands on the middle point.
#[test]
fn spline_window_offset_and_t_zero() {
    let s = ripple();
    s.st.borrow_mut().phase = 0.0;
    let shore = line_points(true, 5);
    s.compute_spline_points(&shore, 1, 0.0);
    assert!(near(s.st.borrow().water_vertex.x, 32.0));
}

/// Behaviour: at parameter 1 the curve reaches the next middle point; at 0.5 it is halfway.
/// Why: the B-spline reproduces straight lines, so on collinear points it moves linearly with the parameter.
#[test]
fn spline_interpolates_linearly_on_a_line() {
    let s = ripple();
    let shore = line_points(true, 4);
    s.st.borrow_mut().phase = 0.0;
    s.compute_spline_points(&shore, 0, 1.0);
    assert!(near(s.st.borrow().land_vertex.x, 32.0));
    s.st.borrow_mut().phase = 0.0;
    s.compute_spline_points(&shore, 0, 0.5);
    assert!(near(s.st.borrow().land_vertex.x, 24.0));
}

/// Behaviour: the ribbon widths come from the tables at the current zoom level.
/// Why: the original indexes the width tables with the zoom stored in the object.
#[test]
fn spline_uses_zoom_tables() {
    let s = ripple();
    *lock(&K_WATER_SIDE_RIBBON_WIDTH) = vec![3.0, 6.0];
    *lock(&K_LAND_SIDE_RIBBON_WIDTH) = vec![2.0, 4.0];
    {
        let mut st = s.st.borrow_mut();
        st.zoom = 1;
        st.phase = 0.0;
    }
    let shore = line_points(true, 4);
    s.compute_spline_points(&shore, 0, 0.0);
    assert!(near(s.st.borrow().water_vertex.z, -6.0));
    assert!(near(s.st.borrow().land_vertex.z, 4.0));
}

// ---------------------------------------------------------------- ripple creation and preparation

/// Behaviour: preparing a ripple picks a frame inside the binding, a duration from the tuning range and clears the elapsed time.
/// Why: the frame is a random index below the binding's frame count and the duration is drawn between the minimum and maximum microseconds per frame.
#[test]
fn prepare_picks_frame_and_duration() {
    let s = ripple();
    set_alpha_params(&s);
    let mut r = with_vertices((0..8).map(|_| vtx(0.0, 0.0)).collect());
    r.elapsed = 55;
    s.prepare_ripple_for_display(&mut r);
    assert!(r.frame < 4);
    assert_eq!(r.frame_duration, 700);
    assert_eq!(r.elapsed, 0);
}

/// Behaviour: frames are spread over the binding's frames across many ripples.
/// Why: each ripple starts at a random frame so neighbouring ripples do not animate in lock step.
#[test]
fn prepare_frames_vary() {
    let s = ripple();
    set_alpha_params(&s);
    let mut seen = [false; 4];
    for _ in 0..200 {
        let mut r = with_vertices((0..4).map(|_| vtx(0.0, 0.0)).collect());
        s.prepare_ripple_for_display(&mut r);
        seen[usize::try_from(r.frame).unwrap()] = true;
    }
    assert!(seen.iter().all(|&b| b));
}

/// Behaviour: an odd vertex count loses its last vertex.
/// Why: the strip is made of water/land pairs, so a dangling vertex is dropped.
#[test]
fn prepare_drops_odd_vertex() {
    let s = ripple();
    set_alpha_params(&s);
    let mut r = with_vertices((0..17).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    assert_eq!(r.vertices.len(), 16);
}

/// Behaviour: alpha rises step by step from both ends of the strip, water vertices on even slots and land vertices on odd slots.
/// Why: with 16 vertices and 5 configured steps only 4 fit (a quarter of the count); each end starts at the configured start alpha and adds the per-side increment, so the ripple fades in toward the middle.
#[test]
fn prepare_alpha_ramps_from_both_ends() {
    let s = ripple();
    set_alpha_params(&s);
    let mut r = with_vertices((0..16).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    let a = alphas(&r);
    assert_eq!(&a[0..8], &[10, 5, 30, 15, 50, 25, 70, 35]);
    assert_eq!(&a[8..16], &[70, 35, 50, 25, 30, 15, 10, 5]);
}

/// Behaviour: the ramp never exceeds the alpha cap of the zoom level.
/// Why: each step is the smaller of the incremented value and the cap for water or land.
#[test]
fn prepare_alpha_is_capped() {
    let s = ripple();
    set_alpha_params(&s);
    *lock(&K_WATER_VERTEX_ALPHA) = vec![40];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![12];
    let mut r = with_vertices((0..16).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    let a = alphas(&r);
    assert_eq!(&a[0..8], &[10, 5, 30, 12, 40, 12, 40, 12]);
}

/// Behaviour: the cap is read at the current zoom level.
/// Why: the alpha tables have one entry per zoom level.
#[test]
fn prepare_alpha_cap_follows_zoom() {
    let s = ripple();
    set_alpha_params(&s);
    *lock(&K_WATER_VERTEX_ALPHA) = vec![100, 20];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![50, 50];
    s.st.borrow_mut().zoom = 1;
    let mut r = with_vertices((0..16).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    let a = alphas(&r);
    assert_eq!(&a[0..8], &[10, 5, 20, 15, 20, 25, 20, 35]);
}

/// Behaviour: with fewer configured steps than the strip could hold, only that many steps are written at each end and the middle keeps its alpha.
/// Why: the step count is the smaller of the setting and a quarter of the vertex count.
#[test]
fn prepare_alpha_limited_by_step_setting() {
    let s = ripple();
    set_alpha_params(&s);
    K_ALPHA_INCREMENT_STEPS.store(2, Ordering::Relaxed);
    let mut r = with_vertices((0..16).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    let a = alphas(&r);
    assert_eq!(&a[0..4], &[10, 5, 30, 15]);
    assert!(a[4..12].iter().all(|&v| v == 255));
    assert_eq!(&a[12..16], &[30, 15, 10, 5]);
}

/// Behaviour: a four-vertex strip gets one step at each end covering all vertices.
/// Why: four vertices give a quarter of one step; the front writes the first pair and the back the last pair.
#[test]
fn prepare_alpha_four_vertices() {
    let s = ripple();
    set_alpha_params(&s);
    let mut r = with_vertices((0..4).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    assert_eq!(alphas(&r), vec![10, 5, 10, 5]);
}

/// Behaviour: a strip too short for one step keeps its alpha untouched, but is still given a frame and duration.
/// Why: the alpha code returns when the step count is zero, after the animation fields are set.
#[test]
fn prepare_short_strip_has_no_alpha_ramp() {
    let s = ripple();
    set_alpha_params(&s);
    let mut r = with_vertices((0..3).map(|_| vtx(0.0, 0.0)).collect());
    s.prepare_ripple_for_display(&mut r);
    assert_eq!(r.vertices.len(), 2);
    assert_eq!(alphas(&r), vec![255, 255]);
    assert_eq!(r.frame_duration, 700);
}

/// Behaviour: creating ripples derives the start alpha as a tenth of each cap and the step as nine tenths of the cap divided by the step count.
/// Why: the fade runs from 10 percent of the maximum alpha up to the maximum in the configured number of steps.
#[test]
fn create_ripples_derives_alpha_parameters() {
    let s = ripple();
    s.create_ripples();
    let st = s.st.borrow();
    assert_eq!(st.water_alpha_start, 10);
    assert_eq!(st.land_alpha_start, 5);
    assert_eq!(st.water_alpha_step, 18);
    assert_eq!(st.land_alpha_step, 9);
}

/// Behaviour: the alpha step is never below 1.
/// Why: a tiny cap divided by the step count would give 0 and the ripple would never fade, so the original raises it to 1.
#[test]
fn create_ripples_alpha_step_floor_is_one() {
    let s = ripple();
    *lock(&K_WATER_VERTEX_ALPHA) = vec![5];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![5];
    s.create_ripples();
    let st = s.st.borrow();
    assert_eq!(st.water_alpha_step, 1);
    assert_eq!(st.land_alpha_step, 1);
}

/// Behaviour: creating ripples resets the phase, sets the width variation to variation times width and puts the caps in the template vertices.
/// Why: the wobble restarts for each rebuild and the vertex templates carry the maximum alpha before fading.
#[test]
fn create_ripples_sets_vertex_templates() {
    let s = ripple();
    s.st.borrow_mut().phase = 3.0;
    s.create_ripples();
    let st = s.st.borrow();
    assert_eq!(st.phase, 0.0);
    assert!(near(st.width_variation, 1.5));
    assert_eq!(st.water_vertex.color[3], 100);
    assert_eq!(st.land_vertex.color[3], 50);
}

// ---------------------------------------------------------------- starting ripples

/// Behaviour: starting a ripple on a shore appends an empty ripple and makes it current; a current
/// ripple with at most 7 vertices is emptied and reused, a longer one is kept and a new one appended.
/// Why: with no current ripple the original pushes a zeroed record to the end of the shore's list,
/// and it reuses the current ripple only when its vertex count is 7 or less.
#[test]
fn start_new_ripple_appends() {
    let s = ripple();
    let mut shore = TShore::default();
    let mut cur = None;
    s.start_new_ripple(&mut shore, &mut cur);
    assert_eq!(cur, Some(0));
    assert_eq!(shore.ripples.len(), 1);
    shore.ripples[0].vertices = vec![vtx(16.0, 16.0); 7];
    s.start_new_ripple(&mut shore, &mut cur);
    assert_eq!(cur, Some(0));
    assert_eq!(shore.ripples.len(), 1);
    assert!(shore.ripples[0].vertices.is_empty());
    shore.ripples[0].vertices = vec![vtx(16.0, 16.0); 8];
    s.start_new_ripple(&mut shore, &mut cur);
    assert_eq!(cur, Some(1));
    assert_eq!(shore.ripples.len(), 2);
    assert_eq!(shore.ripples[0].vertices.len(), 8);
}

/// Behaviour: a current ripple with up to 7 vertices is emptied and reused; one with 8 or more is kept and a new one starts.
/// Why: too-short ripples are not worth displaying, so the original recycles them instead of leaving them in the list.
#[test]
fn start_new_ripple_reuses_short_ones() {
    let s = ripple();
    let mut shore = TShore::default();
    shore.ripples.push(with_vertices((0..7).map(|_| vtx(0.0, 0.0)).collect()));
    let mut cur = Some(0);
    s.start_new_ripple(&mut shore, &mut cur);
    assert_eq!(shore.ripples.len(), 1);
    assert!(shore.ripples[0].vertices.is_empty());
    assert_eq!(cur, Some(0));

    shore.ripples[0].vertices = (0..8).map(|_| vtx(0.0, 0.0)).collect();
    s.start_new_ripple(&mut shore, &mut cur);
    assert_eq!(shore.ripples.len(), 2);
    assert_eq!(shore.ripples[0].vertices.len(), 8);
    assert_eq!(cur, Some(1));
}

// ---------------------------------------------------------------- animation

/// Behaviour: a ripple does not change frame before its duration has passed.
/// Why: the elapsed time just accumulates until it reaches the frame duration.
#[test]
fn tick_accumulates_below_duration() {
    let s = ripple();
    let mut r = TRipple { frame: 1, frame_duration: 1000, elapsed: 300, ..TRipple::default() };
    s.tick_ripple(&mut r, 400);
    assert_eq!((r.frame, r.elapsed, r.frame_duration), (1, 700, 1000));
}

/// Behaviour: reaching the duration exactly advances the frame, draws a new duration and clears the elapsed time.
/// Why: the original only waits while the elapsed time is strictly below the duration.
#[test]
fn tick_advances_frame_at_duration() {
    let s = ripple();
    let mut r = TRipple { frame: 1, frame_duration: 1000, elapsed: 600, ..TRipple::default() };
    s.tick_ripple(&mut r, 400);
    assert_eq!((r.frame, r.elapsed, r.frame_duration), (2, 0, 700));
}

/// Behaviour: after the last frame the ripple returns to frame 0.
/// Why: the frame wraps when it reaches the binding's frame count.
#[test]
fn tick_wraps_after_last_frame() {
    let s = ripple();
    let mut r = TRipple { frame: 3, frame_duration: 10, elapsed: 0, ..TRipple::default() };
    s.tick_ripple(&mut r, 10);
    assert_eq!(r.frame, 0);
}

/// Behaviour: a long tick moves only one frame.
/// Why: the original advances once per call however much time passed, and discards the excess.
#[test]
fn tick_moves_one_frame_per_call() {
    let s = ripple();
    let mut r = TRipple { frame: 0, frame_duration: 10, elapsed: 0, ..TRipple::default() };
    s.tick_ripple(&mut r, 100_000);
    assert_eq!((r.frame, r.elapsed), (1, 0));
}

/// Behaviour: the animation tick advances every ripple of every shore.
/// Why: it walks all shores and ticks each ripple with the elapsed time.
#[test]
fn animation_tick_advances_all_ripples() {
    let s = ripple();
    s.st.borrow_mut().shadow_quality = 1;
    let mk = || TRipple { frame_duration: 1_000_000, ..TRipple::default() };
    s.st.borrow_mut().shores.push(TShore { ripples: vec![mk(), mk()], ..TShore::default() });
    s.st.borrow_mut().shores.push(TShore { ripples: vec![mk()], ..TShore::default() });
    s.do_animation_tick(250);
    let st = s.st.borrow();
    assert!(st.shores.iter().flat_map(|sh| sh.ripples.iter()).all(|r| r.elapsed == 250));
}

/// Behaviour: with shadows off (quality 0) the animation tick does nothing.
/// Why: the original returns at once when the quality field is zero.
#[test]
fn animation_tick_is_off_without_quality() {
    let s = ripple();
    s.st.borrow_mut().shadow_quality = 0;
    s.st.borrow_mut().shores.push(TShore {
        ripples: vec![TRipple { frame_duration: 1_000_000, ..TRipple::default() }],
        ..TShore::default()
    });
    {
        let mut st = s.st.borrow_mut();
        st.dirty = true;
        st.elapsed_time = 5;
    }
    s.do_animation_tick(250);
    assert_eq!(s.st.borrow().shores[0].ripples[0].elapsed, 0);
    assert_eq!(s.st.borrow().elapsed_time, 5);
}

/// Behaviour: while a rebuild is pending the tick adds to the wait timer, and the rebuild only happens past 2,000,000.
/// Why: terrain edits are batched; the shores are rebuilt two seconds after the last edit.
#[test]
fn animation_tick_counts_down_pending_rebuild() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.shadow_quality = 1;
        st.dirty = true;
        st.elapsed_time = 1_000;
    }
    s.do_animation_tick(500);
    assert_eq!(s.st.borrow().elapsed_time, 1_500);
    assert!(s.st.borrow().dirty);
}

/// Behaviour: when the water vertex count exceeds the stored count plus a tenth of the squared minimum shore size, a rebuild is scheduled and the timer restarts.
/// Why: the original watches for new water (for example a lake dug by the player) and rebuilds after a delay.
#[test]
fn animation_tick_schedules_rebuild_on_new_water() {
    let s = ripple();
    {
        let mut st = s.st.borrow_mut();
        st.shadow_quality = 1;
        st.water_vertex_count = 0;
        st.elapsed_time = 9;
    }
    let t = Rc::new(SeaTerrain { water_vertices: Cell::new(10) });
    let dynt: Rc<dyn TerrainInterface> = t.clone();
    *s.terrain.borrow_mut() = Some(dynt);
    s.do_animation_tick(1);
    assert!(!s.st.borrow().dirty, "10 vertices equals the threshold 10 * 10 / 10");
    t.water_vertices.set(11);
    s.do_animation_tick(1);
    assert!(s.st.borrow().dirty);
    assert_eq!(s.st.borrow().elapsed_time, 0);
}

// ---------------------------------------------------------------- intersection tests

fn sample_ripple(frame: u32) -> TRipple {
    TRipple {
        frame,
        bound_rect: rect(0, 0, 12, 12),
        rects: vec![rect(0, 0, 1, 1), rect(10, 10, 12, 12)],
        ..TRipple::default()
    }
}

/// Behaviour: a rectangle outside the ripple's overall bounds does not intersect.
/// Why: the overall bound is checked first and rejects without looking at the parts.
#[test]
fn intersects_ripple_outside_bounds() {
    let s = ripple();
    let r = sample_ripple(0);
    assert!(!s.intersects_ripple(&rect(13, 13, 20, 20), &r));
    assert!(!s.intersects_ripple(&rect(-5, -5, -1, -1), &r));
}

/// Behaviour: inside the overall bounds but between the parts also gives no intersection.
/// Why: a ripple is a thin strip; its bounding box is much larger than the area it covers, so each part is tested.
#[test]
fn intersects_ripple_between_parts() {
    let s = ripple();
    let r = sample_ripple(0);
    assert!(!s.intersects_ripple(&rect(5, 5, 8, 8), &r));
}

/// Behaviour: touching a part, even at a single shared cell, intersects.
/// Why: all comparisons are inclusive of the edge cells.
#[test]
fn intersects_ripple_touching_part() {
    let s = ripple();
    let r = sample_ripple(0);
    assert!(s.intersects_ripple(&rect(12, 12, 15, 15), &r));
    assert!(s.intersects_ripple(&rect(1, 1, 3, 3), &r));
    assert!(s.intersects_ripple(&rect(11, 0, 11, 11), &r));
}

/// Behaviour: removing intersected ripples keeps the others in order and reports success.
/// Why: the original erases from the list while walking it, so the survivors keep their relative order.
#[test]
fn intersects_ripples_removes_hits_in_order() {
    let s = ripple();
    let shore = TShore {
        rect: rect(0, 0, 12, 12),
        ripples: vec![
            TRipple { frame: 1, bound_rect: rect(0, 0, 1, 1), rects: vec![rect(0, 0, 1, 1)], ..TRipple::default() },
            TRipple {
                frame: 2,
                bound_rect: rect(10, 10, 12, 12),
                rects: vec![rect(10, 10, 12, 12)],
                ..TRipple::default()
            },
            TRipple { frame: 3, bound_rect: rect(0, 0, 1, 1), rects: vec![rect(0, 0, 1, 1)], ..TRipple::default() },
        ],
        ..TShore::default()
    };
    s.st.borrow_mut().shores.push(shore);
    assert!(s.intersects_ripples(&rect(0, 0, 1, 1)));
    let frames: Vec<u32> = s.st.borrow().shores[0].ripples.iter().map(|r| r.frame).collect();
    assert_eq!(frames, vec![2]);
}

/// Behaviour: when nothing is hit nothing is removed and the answer is false.
/// Why: the return value tells the edit handler whether a ripple was erased.
#[test]
fn intersects_ripples_no_hit() {
    let s = ripple();
    assert!(!s.intersects_ripples(&rect(0, 0, 5, 5)), "no shores at all");
    s.st.borrow_mut().shores.push(TShore {
        rect: rect(0, 0, 12, 12),
        ripples: vec![sample_ripple(0)],
        ..TShore::default()
    });
    assert!(!s.intersects_ripples(&rect(5, 5, 8, 8)));
    assert_eq!(s.st.borrow().shores[0].ripples.len(), 1);
}

/// Behaviour: a shore whose own rectangle misses the query keeps all its ripples.
/// Why: the shore rectangle is a filter applied before any single ripple is looked at.
#[test]
fn intersects_ripples_skips_far_shores() {
    let s = ripple();
    let mut shore = TShore { rect: rect(100, 100, 110, 110), ripples: vec![sample_ripple(0)], ..TShore::default() };
    shore.ripples[0].bound_rect = rect(0, 0, 12, 12);
    s.st.borrow_mut().shores.push(shore);
    s.st.borrow_mut().shores.push(TShore {
        rect: K_NON_INTX_RECT,
        ripples: vec![sample_ripple(1)],
        ..TShore::default()
    });
    assert!(!s.intersects_ripples(&rect(0, 0, 1, 1)));
    assert_eq!(s.st.borrow().shores[0].ripples.len(), 1);
    assert_eq!(s.st.borrow().shores[1].ripples.len(), 1);
}

// ---------------------------------------------------------------- terrain edits

/// Behaviour: an edit with no area is ignored.
/// Why: the original returns when the edit's width times height is not positive, without touching the accumulator.
#[test]
fn edit_without_area_is_ignored() {
    let s = ripple();
    s.do_on_terrain_edit(&*edit_msg(5, 5, 5, 20));
    let st = s.st.borrow();
    assert_eq!(st.edit_area, 0);
    assert!(!st.dirty);
}

/// Behaviour: small edits add their area to a running total and nothing else happens until it passes the threshold.
/// Why: many tiny edits (a brush stroke) are batched; the area accumulator is only tested against the limit, then reset.
#[test]
fn edit_area_accumulates_until_threshold() {
    let s = ripple();
    s.do_on_terrain_edit(&*edit_msg(0, 0, 20, 20));
    assert_eq!(s.st.borrow().edit_area, 400);
    s.do_on_terrain_edit(&*edit_msg(0, 0, 20, 20));
    assert_eq!(s.st.borrow().edit_area, 800);
    assert!(!s.st.borrow().dirty);
    s.do_on_terrain_edit(&*edit_msg(0, 0, 20, 20));
    assert_eq!(s.st.borrow().edit_area, 0, "1200 passes 850 and the total restarts");
}

/// Behaviour: a total exactly equal to the threshold does not trigger the test.
/// Why: the original only continues when the total is strictly above the threshold.
#[test]
fn edit_area_equal_to_threshold_waits() {
    let s = ripple();
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(400, Ordering::Relaxed);
    s.do_on_terrain_edit(&*edit_msg(0, 0, 20, 20));
    assert_eq!(s.st.borrow().edit_area, 400);
}

/// Behaviour: a large edit with no ripple under it schedules a rebuild and restarts the wait timer.
/// Why: new land or water changes the shore line; an accumulated edit of 401 cells or more triggers a rebuild.
#[test]
fn large_edit_schedules_rebuild() {
    let s = ripple();
    s.st.borrow_mut().elapsed_time = 77;
    s.do_on_terrain_edit(&*edit_msg(0, 0, 40, 40));
    let st = s.st.borrow();
    assert!(st.dirty);
    assert_eq!(st.elapsed_time, 0);
    assert_eq!(st.edit_rect, rect(0, 0, 40, 40));
}

/// Behaviour: a small edit away from the ripples only records its rectangle.
/// Why: the union of recent small edits must reach 401 cells before the shores are rebuilt.
#[test]
fn small_edit_only_records_rectangle() {
    let s = ripple();
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(100, Ordering::Relaxed);
    s.do_on_terrain_edit(&*edit_msg(0, 0, 15, 15));
    let st = s.st.borrow();
    assert!(!st.dirty);
    assert_eq!(st.edit_rect, rect(0, 0, 15, 15));
    assert_eq!(st.edit_area, 0);
}

/// Behaviour: two small edits far apart together schedule a rebuild.
/// Why: the recorded edits are merged into one rectangle whose area is compared with 401.
#[test]
fn merged_small_edits_schedule_rebuild() {
    let s = ripple();
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(100, Ordering::Relaxed);
    s.do_on_terrain_edit(&*edit_msg(0, 0, 15, 15));
    s.do_on_terrain_edit(&*edit_msg(30, 30, 45, 45));
    let st = s.st.borrow();
    assert!(st.dirty);
    assert_eq!(st.edit_rect, rect(0, 0, 45, 45));
}

/// Behaviour: once a rebuild is scheduled further edits that touch no ripple leave the recorded rectangle alone.
/// Why: the original returns before merging when the rebuild flag is already set.
#[test]
fn edit_after_dirty_does_not_record() {
    let s = ripple();
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(100, Ordering::Relaxed);
    s.st.borrow_mut().dirty = true;
    s.do_on_terrain_edit(&*edit_msg(0, 0, 15, 15));
    assert_eq!(s.st.borrow().edit_rect, rect(i32::MAX, i32::MAX, i32::MIN, i32::MIN));
}

/// Behaviour: an edit on top of a ripple erases that ripple and schedules a rebuild even when the edit is small.
/// Why: a ripple under edited terrain is stale at once; the original treats a successful erase as a reason to rebuild without the 401-cell test.
#[test]
fn edit_over_ripple_erases_and_rebuilds() {
    let s = ripple();
    K_TERRAIN_UPDATE_AREA_THRESHOLD.store(100, Ordering::Relaxed);
    s.st.borrow_mut().shores.push(TShore {
        rect: rect(0, 0, 12, 12),
        ripples: vec![sample_ripple(0)],
        ..TShore::default()
    });
    s.do_on_terrain_edit(&*edit_msg(0, 0, 15, 15));
    let st = s.st.borrow();
    assert!(st.dirty);
    assert!(st.shores[0].ripples.is_empty());
}

// ---------------------------------------------------------------- drawing

/// Behaviour: without a texture binding nothing is drawn and the answer is false.
/// Why: the original returns false at once when the binding is missing.
#[test]
fn draw_without_binding() {
    let s = ripple();
    *s.binding.borrow_mut() = None;
    let mut dc = draw_log(true);
    assert!(!s.draw_ripple(&with_vertices(vec![vtx(0.0, 0.0)]), &mut dc));
    assert!(dc.textures.is_empty() && dc.prims.is_empty());
}

/// Behaviour: a ripple outside the view frustum is skipped.
/// Why: the ripple's box is tested against the frustum first; if it is out nothing is bound or drawn.
#[test]
fn draw_outside_frustum() {
    let s = ripple();
    let mut dc = draw_log(false);
    assert!(!s.draw_ripple(&with_vertices(vec![vtx(0.0, 0.0)]), &mut dc));
    assert!(dc.textures.is_empty() && dc.prims.is_empty());
}

/// Behaviour: a visible ripple binds the texture of its current frame on stage 0 and draws all its vertices as one strip.
/// Why: the frame picks the driver texture from the binding; the strip primitive (type 7, vertex format 10) takes the whole vertex list.
#[test]
fn draw_visible_ripple() {
    let s = ripple();
    let mut r = with_vertices((0..6).map(|_| vtx(0.0, 0.0)).collect());
    r.frame = 2;
    let mut dc = draw_log(true);
    assert!(s.draw_ripple(&r, &mut dc));
    assert_eq!(dc.textures, vec![(300, 0)]);
    assert_eq!(dc.prims, vec![(7, 10, 6, 6)]);
}

/// A mod that omits the alpha tables must not panic the ripple creation (the tables are empty).
#[test]
fn create_ripples_with_empty_tuning_tables_does_not_panic() {
    let s = ripple();
    lock(&K_WATER_VERTEX_ALPHA).clear();
    lock(&K_LAND_VERTEX_ALPHA).clear();
    s.create_ripples();
    *lock(&K_WATER_VERTEX_ALPHA) = vec![100];
    *lock(&K_LAND_VERTEX_ALPHA) = vec![50];
    *lock(&K_WATER_SIDE_RIBBON_WIDTH_VARIATION) = Vec::new();
    s.create_ripples();
}
