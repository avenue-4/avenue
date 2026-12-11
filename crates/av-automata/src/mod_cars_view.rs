//! The view object that draws the traffic mods' cars.
//! The animation tick collects the frame's cars from `traffic_frame` / `traffic_draw` into [`crate::mod_hooks::with_mod_cars`]. This view object, in the 3D renderer's view object list 5 alongside the path overlay views, draws each one as a car-sized box on the terrain in its renderer `Update`. Its colour is the trip's purpose, or the mod's debug tint when the mod sets one.
//! It is added to the renderer only while a mod is loaded ([`ensure_in_renderer`], from the animation tick), so with no mod the renderer's lists are unchanged.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::*;
use avenue_mod_api::CarInstance;

use crate::path_info_view::{PathInfoVertex, PathInfoView};
use crate::view_input_control_automata_debug::ViewObject3D;
use framework::cast::*;

/// A car box: length, width and height in metres (a sedan; the cell side is 16 m).
const CAR_LENGTH: f32 = 4.4;
const CAR_WIDTH: f32 = 1.9;
const CAR_HEIGHT: f32 = 1.4;
/// Lift off the ground so the box does not z-fight the road.
const GROUND_CLEARANCE: f32 = 0.2;
/// Vertices of one box: top and four sides, two triangles each.
pub const VERTS_PER_CAR: usize = 30;
/// Cars per `DrawPrims` call.
const CARS_PER_DRAW: usize = 64;
/// `eGDPrimType` 0 (a triangle list: `LOOKUP_PRIMITIVE_TYPE[0]` = `D3DPT_TRIANGLELIST`) and
/// `eGDVertexFormat` 1 (x, y, z, colour bytes), the format `PathInfoView::Update` draws.
const PRIM_TRIANGLES: u32 = 0;
const VERTEX_FORMAT: u32 = 1;

/// The colour (vertex colour bytes, alpha last) of a car: the debug tint (1 waiting at a junction,
/// 2 on a detour, 3 inside a junction box) or else the trip's purpose (0 work, 1 shopping, 2 home,
/// 3 regional); a parked car is dimmer.
pub fn car_color(car: &CarInstance) -> [u8; 4] {
    let c = match (car.tint, car.style) {
        (1, _) => [0xff, 0x20, 0x20],
        (2, _) => [0xff, 0x20, 0xff],
        (3, _) => [0x20, 0xff, 0xff],
        (_, 0) => [0x30, 0x60, 0xff],
        (_, 1) => [0xff, 0xd0, 0x20],
        (_, 2) => [0xf0, 0xf0, 0xf0],
        _ => [0x30, 0xd0, 0x40],
    };
    let k = if car.parked { 0.6 } else { 1.0 };
    let s = |v: u8| (f32::from(v) * k).trunc_sat::<u8>();
    [s(c[0]), s(c[1]), s(c[2]), 0xff]
}

/// The 30 vertices of a car's box, its bottom at `ground` + the car's lift, along its heading.
pub fn car_box(car: &CarInstance, ground: f32) -> [PathInfoVertex; VERTS_PER_CAR] {
    let [hx, hz] = car.heading;
    let n = (hx * hx + hz * hz).sqrt();
    let (fx, fz) = if n > 1e-5 { (hx / n, hz / n) } else { (1.0, 0.0) };
    let (l, w) = (CAR_LENGTH * 0.5, CAR_WIDTH * 0.5);
    // Corners of the footprint: front-left, front-right, back-right, back-left.
    let foot = [(l, w), (l, -w), (-l, -w), (-l, w)].map(|(a, b)| (car.x + fx * a - fz * b, car.z + fz * a + fx * b));
    let y0 = ground + car.lift + GROUND_CLEARANCE;
    let y1 = y0 + CAR_HEIGHT;
    let top = car_color(car);
    let side = {
        let d = |v: u8| (f32::from(v) * 0.7).trunc_sat::<u8>();
        [d(top[0]), d(top[1]), d(top[2]), top[3]]
    };
    let v = |(x, z): (f32, f32), y: f32, color: [u8; 4]| PathInfoVertex { x, y, z, color };
    let mut out = [PathInfoVertex::default(); VERTS_PER_CAR];
    let mut i = 0;
    let mut quad = |a: PathInfoVertex, b: PathInfoVertex, c: PathInfoVertex, d: PathInfoVertex| {
        for p in [a, b, c, a, c, d] {
            out[i] = p;
            i += 1;
        }
    };
    quad(v(foot[0], y1, top), v(foot[1], y1, top), v(foot[2], y1, top), v(foot[3], y1, top));
    for k in 0..4 {
        let (a, b) = (foot[k], foot[(k + 1) % 4]);
        quad(v(a, y0, side), v(b, y0, side), v(b, y1, side), v(a, y1, side));
    }
    out
}

/// The draw calls of [`ModCarsView::update_with`] (the av_scene3d `DrawContext` in the game, a
/// recorder in the tests).
pub trait CarsDrawContext {
    fn reset_model_view_transform(&mut self);
    fn set_render_state(&mut self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits);
    /// A triangle list of format 1.
    fn draw_triangles(&mut self, verts: &[PathInfoVertex]);
}

struct S3dCarsDraw<'a>(&'a ::av_scene3d::draw_context::DrawContext);

impl CarsDrawContext for S3dCarsDraw<'_> {
    fn reset_model_view_transform(&mut self) {
        self.0.reset_model_view_transform();
    }
    fn set_render_state(&mut self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        self.0.set_render_state(state);
    }
    fn draw_triangles(&mut self, verts: &[PathInfoVertex]) {
        let count = u32::try_from(verts.len()).expect("a draw call's vertices fit in u32");
        // SAFETY: `verts` holds `count` vertices of format 1 (16 bytes each, repr(C)); the driver reads
        // them during the call.
        unsafe { self.0.draw_prims_buffer(PRIM_TRIANGLES, VERTEX_FORMAT, count, verts.as_ptr().cast::<u8>()) }
    }
}

thread_local! {
    /// The view object of this thread's renderer (one, reused across cities).
    static VIEW: RefCell<Option<Rc<ModCarsView>>> = const { RefCell::new(None) };
    /// Cars the last `Update` drew (tests and tools).
    static DRAWN: Cell<usize> = const { Cell::new(0) };
}

/// Cars the view drew in its last `Update`.
pub fn cars_drawn() -> usize {
    DRAWN.with(Cell::get)
}

/// The view object drawing the mods' cars.
#[derive(Default)]
pub struct ModCarsView {
    base: ViewObject3D,
    /// The render state for the overlay, with the depth test on: untextured vertex colours, tested against the scene's depth.
    render_state: Cell<::av_scene3d::packed_render_state::PackedRenderStateBits>,
}

impl ModCarsView {
    pub fn new() -> Rc<Self> {
        let path_view = PathInfoView::new();
        path_view.pack_state();
        Rc::new(ModCarsView { base: ViewObject3D::default(), render_state: Cell::new(path_view.render_state.get()) })
    }

    /// Draws `cars`, each on the ground `ground(x, z)` returns. Returns the number drawn.
    pub fn update_with(
        &self,
        dc: &mut dyn CarsDrawContext,
        cars: &[CarInstance],
        ground: &dyn Fn(f32, f32) -> f32,
    ) -> usize {
        if cars.is_empty() {
            return 0;
        }
        dc.reset_model_view_transform();
        dc.set_render_state(&self.render_state.get());
        let mut verts = Vec::with_capacity(CARS_PER_DRAW * VERTS_PER_CAR);
        for chunk in cars.chunks(CARS_PER_DRAW) {
            verts.clear();
            for car in chunk {
                verts.extend_from_slice(&car_box(car, ground(car.x, car.z)));
            }
            dc.draw_triangles(&verts);
        }
        cars.len()
    }
}

/// Puts the view object in the current renderer's list 5 once (a renderer that lost it, a new city or
/// a new renderer, gets it again). Called from the animation tick only while a mod is loaded.
pub fn ensure_in_renderer() {
    let Some(r) = ctx().try_renderer() else { return };
    let view = VIEW.with(|v| v.borrow_mut().get_or_insert_with(ModCarsView::new).clone());
    let obj: Rc<dyn ViewObject3DInterface> = view;
    if !r.find_view_object(Some(&obj)) {
        r.add_view_object(Some(&obj), 5, 1000);
    }
}

impl Object for ModCarsView {
    framework::interfaces! { ModCarsView {
        dyn Object,
    } }
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release(),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ViewObject3DInterface for ModCarsView {
    /// The frame's mod cars ([`crate::mod_hooks::with_mod_cars`]) on the terrain's altitude.
    fn update(&self, dc: &DrawContext) -> bool {
        let dc: &::av_iface::DrawContext = dc;
        let terrain = ctx().try_terrain();
        let ground = |x: f32, z: f32| terrain.as_ref().map_or(0.0, |t| t.get_altitude(x, z));
        let n = crate::mod_hooks::with_mod_cars(|cars| self.update_with(&mut S3dCarsDraw(dc), cars, &ground));
        DRAWN.with(|d| d.set(n));
        true
    }
    fn pick(
        &self,
        ray_start: &Vector3,
        ray_end: &Vector3,
        draw_context: Option<&DrawContext>,
        out_hit_point: Option<&mut [f32; 3]>,
    ) -> bool {
        self.base.pick(ray_start, ray_end, draw_context, out_hit_point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(id: u32, x: f32, z: f32, heading: [f32; 2]) -> CarInstance {
        CarInstance { id, x, z, lift: 0.0, heading, style: 0, parked: false, tint: 0 }
    }

    #[derive(Default)]
    struct Rec {
        calls: Vec<Vec<PathInfoVertex>>,
        states: usize,
    }
    impl CarsDrawContext for Rec {
        fn reset_model_view_transform(&mut self) {}
        fn set_render_state(&mut self, _: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
            self.states += 1;
        }
        fn draw_triangles(&mut self, verts: &[PathInfoVertex]) {
            self.calls.push(verts.to_vec());
        }
    }

    /// Behaviour: each car is a box of 10 triangles around its position, on the ground plus its lift,
    /// as long as a car along its heading. Why: port-only; the mod's `CarInstance` is in world metres
    /// (`avenue_mod_api::CarInstance`), the units the renderer draws in.
    #[test]
    fn a_car_is_a_box_on_the_ground_along_its_heading() {
        let b = car_box(&car(1, 100.0, 200.0, [0.0, 1.0]), 30.0);
        let (xs, zs, ys): (Vec<f32>, Vec<f32>, Vec<f32>) =
            (b.iter().map(|v| v.x).collect(), b.iter().map(|v| v.z).collect(), b.iter().map(|v| v.y).collect());
        let span = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min);
        assert!((span(&zs) - CAR_LENGTH).abs() < 1e-4, "heading +z: the length runs along z");
        assert!((span(&xs) - CAR_WIDTH).abs() < 1e-4);
        assert!(ys.iter().all(|&y| (30.0 + GROUND_CLEARANCE..=30.0 + GROUND_CLEARANCE + CAR_HEIGHT).contains(&y)));
    }

    /// Behaviour: the debug tint wins over the purpose colour. Why: the mod's debug overlay
    /// (`debug_overlay` setting) shows waiting, detouring and junction cars by tint.
    #[test]
    fn the_debug_tint_colours_the_car() {
        let mut c = car(1, 0.0, 0.0, [1.0, 0.0]);
        let plain = car_color(&c);
        c.tint = 1;
        assert_ne!(car_color(&c), plain);
        assert_eq!(car_color(&c), [0xff, 0x20, 0x20, 0xff]);
    }

    /// Behaviour: `Update` draws every car of the frame (in batches) with one render state, and nothing
    /// without cars. Why: port-only; the frame's cars are the mods' answer to `traffic_draw`.
    #[test]
    fn update_draws_every_car_of_the_frame() {
        let view = ModCarsView::new();
        let cars: Vec<CarInstance> = (0..100).map(|i| car(i, i.to_f32_lossy() * 8.0, 50.0, [1.0, 0.0])).collect();
        let mut rec = Rec::default();
        assert_eq!(view.update_with(&mut rec, &cars, &|_, _| 10.0), 100);
        assert_eq!(rec.states, 1);
        assert_eq!(rec.calls.iter().map(Vec::len).sum::<usize>(), 100 * VERTS_PER_CAR);
        let mut none = Rec::default();
        assert_eq!(view.update_with(&mut none, &[], &|_, _| 0.0), 0);
        assert!(none.calls.is_empty());
    }
}
