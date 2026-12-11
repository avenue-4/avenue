//! Regression test: a wind turbine was not being drawn. The base effect's `Update` renders through the overridden render hook, which sets each particle's transform on the model and draws it. A started model-based effect with a live particle must draw its model once per `Update` when a draw context is supplied.
use super::*;
use crate::particle_system::simulator_add_particle;
use crate::particles_effect::{GlobalEffectParams, ParticlesDrawContext};
use ::av_lib::primitive_pool::PrimitivePool;
use av_iface::*;
use std::cell::Cell;

/// A flat terrain map at altitude zero.
struct StubTerrainMap;
impl Object for StubTerrainMap {}
impl FakeTerrainMapInterface for StubTerrainMap {
    fn get_sea_level(&self) -> f32 {
        0.0
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
}

/// A visual effect that counts the `Stop` calls it receives.
#[derive(Default)]
struct StubEffect {
    stops: Cell<u32>,
}
impl Object for StubEffect {}
impl FakeVisualEffectInterface for StubEffect {
    fn stop(&self, _transition: VisualEffectTransitionType) {
        self.stops.set(self.stops.get() + 1);
    }
}

/// A model that counts `SetTransform` and Draw.
#[derive(Default)]
struct CountingModel {
    transforms: Cell<u32>,
    draws: Cell<u32>,
}
impl Object for CountingModel {}
impl ModelInstanceInterface for CountingModel {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        unreachable!()
    }
    fn set_owner(&self, _owner: Option<&Rc<dyn Object>>) {
        unreachable!()
    }
    fn get_custom_data(&self) -> *mut c_void {
        unreachable!()
    }
    fn set_custom_data(&self, _custom_data: *mut c_void) {
        unreachable!()
    }
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        out_bounding_box.min = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        out_bounding_box.max = Vector3 { x: 1.0, y: 4.0, z: 1.0 };
    }
    fn get_world_bounds(&self, _out_bounding_box: &mut BoundingBox) {
        unreachable!()
    }
    fn get_transform(&self, _out_transform: &mut Transform) {
        unreachable!()
    }
    fn set_transform(&self, _transform: &Transform) {
        self.transforms.set(self.transforms.get() + 1);
    }
    fn pick(&self, _pick_context: &mut PickContext) -> bool {
        unreachable!()
    }
    fn draw(&self, _draw_context: &DrawContext, _is_flagged: bool) -> bool {
        self.draws.set(self.draws.get() + 1);
        true
    }
    fn get_properties(&self) -> i32 {
        unreachable!()
    }
    fn set_properties(&self, _properties: i32) {
        unreachable!()
    }
    fn get_draw_attributes(&self) -> [u32; 5] {
        [0, 1.0f32.to_bits(), 1.0f32.to_bits(), 1.0f32.to_bits(), 1.0f32.to_bits()]
    }
    fn set_draw_attributes(&self, _out_draw_attributes: &mut DrawAttributeWords) {}
    fn get_sort_value(&self, _out_sort_value: &mut u32) {
        unreachable!()
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        unreachable!()
    }
}

/// The renderer's `DrawContext`: the state calls do nothing, the view is a camera at the
/// origin looking down -z.
struct Dc {
    sc4: DrawContext,
}
impl ParticlesDrawContext for Dc {
    fn set_self_lit_shade(&self, _c: &Vector3) {}
    fn reset_model_view_transform(&self) {}
    fn set_render_state(&self, _s: &::av_scene3d::packed_render_state::PackedRenderStateBits) {}
    fn reset_shade(&self) {}
    fn f18(&self) -> i32 {
        1
    }
    fn camera_axes(&self) -> [f32; 6] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    }
    fn set_texture(&self, _id: u32, _stage: i32) {}
    fn draw_primitive_pool(&self, _pool: &mut PrimitivePool) -> u64 {
        0
    }
    fn set_model_transform(&self, _t: &Transform) {}
    fn set_render_state_material(
        &self,
        _m: &Material,
        _a: &mut crate::geometry_sourced_particles_effect::GSDrawAttributes,
    ) {
    }
    fn render_mesh(&self, _m: &::av_iface::ModelMesh) {}
    fn model_view(&self) -> FakePerspectiveView {
        FakePerspectiveView {
            camera_position: [0.0; 3],
            view_direction: [0.0, 0.0, -1.0],
            screen_axis_1: [1.0, 0.0, 0.0],
            screen_axis_2: [0.0, 1.0, 0.0],
        }
    }
    fn draw_context(&self) -> &DrawContext {
        &self.sc4
    }
}

fn description() -> Rc<FxParticlesDescription> {
    let mut d = FxParticlesDescription::new();
    d.base.qword_10 = 1;
    d.base.float_18 = 10.0;
    d.base.float_1c = 10.0;
    d.base.vectors_b0 = vec![Vector3 { x: 1.0, y: 1.0, z: 1.0 }];
    d.base.floats_c8 = vec![1.0];
    d.base.floats_e0 = vec![1.0];
    d.base.floats_110 = vec![0.0];
    Rc::new(d)
}

#[test]
fn update_draws_the_model_once_per_live_particle() {
    let tm = Rc::new(StubTerrainMap);
    let e = ModelBasedParticlesEffect::new_rc();
    let model = Rc::new(CountingModel::default());
    {
        let fx = &e.base.effect;
        *fx.description.borrow_mut() = Some(description());
        *fx.terrain.borrow_mut() = Some(tm.clone() as Rc<dyn TerrainMapInterface>);
        fx.set_global_params(Some(Rc::new(GlobalEffectParams::default())));
        fx.suppress_emission();
        fx.sim.started.set(true);
        let mut p = Box::new(crate::particles_effect::EffectsParticle::default());
        p.base.alive = 1;
        p.base.words_4[1] = 10.0f32.to_bits();
        simulator_add_particle(&fx.sim, p);
    }
    e.set_model(Some(model.clone() as Rc<dyn ModelInstanceInterface>));
    let dc = Dc { sc4: DrawContext::new() };
    let ok = e.base.effect.update_impl(&*e, 0.1, Some(&dc));
    assert!(ok, "a started effect's Update returns true");
    assert_eq!(model.transforms.get(), 1, "RenderActiveParticles sets the particle's transform on the model");
    assert_eq!(model.draws.get(), 1, "RenderActiveParticles draws the model once per particle");
}

/// The base class calls overridden methods back while the derived method runs. `SetVoidParams(7)` sets the model through the overridden `SetModel`, and `Stop` hands every particle to the overridden `DestroyParticle`, which stops the effect attached to that particle.
#[test]
fn base_calls_back_into_the_overrides() {
    let e = ModelBasedParticlesEffect::new_rc();
    *e.base.effect.description.borrow_mut() = Some(description());
    let model: Rc<dyn ModelInstanceInterface> = Rc::new(CountingModel::default());
    let arg = &raw const model as *mut c_void;
    assert!(e.set_void_params(VisualEffectParamType(7), &[arg]));
    assert!(e.model().is_some_and(|m| Rc::ptr_eq(&m, &model)), "slot 13 is the derived SetModel");
    assert_eq!(e.st.borrow().model_size, 4.0, "the largest side of the model's box (+0x328)");
    let fx = &e.base.effect;
    fx.sim.started.set(true);
    let mut p = Box::new(crate::particles_effect::EffectsParticle::default());
    p.base.alive = 1;
    p.base.words_4[1] = 10.0f32.to_bits();
    let slave = Rc::new(StubEffect::default());
    p.visual_effect = Some(slave.clone() as Rc<dyn VisualEffectInterface>);
    simulator_add_particle(&fx.sim, p);
    // Transition 1 stops the effect at once: `Stop(t == 0, 0)`.
    e.stop(VisualEffectTransitionType(1));
    assert_eq!(fx.sim.particle_count.get(), 0, "Stop destroys the particles");
    assert_eq!(slave.stops.get(), 1, "slot 20 stops the attached effect");
}
