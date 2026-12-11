//! Regression test for the city cloud flicker: the render pool reserves one quad per particle and writes only those with non-zero alpha, but the buffer keeps every earlier frame's bytes (restarting only zeroes the used counts).
//! This driver refuses the vertex buffer extension, so this pool path is the one live play runs. The fading puffs of `cloudfx_cheap_slave` (alpha 0 at their curve ends) made it draw old quads again every frame.

use super::*;
use crate::particles_description::FxParticlesDescription;

/// What the pool's Draw is asked for: (vertices used, indices used, first quad's corner).
type DrawSeen = (u32, u32, [f32; 3]);

struct Dc(RefCell<Vec<DrawSeen>>);

impl ParticlesDrawContext for Dc {
    fn set_self_lit_shade(&self, _c: &Vector3) {
        unimplemented!()
    }
    fn reset_model_view_transform(&self) {
        unimplemented!()
    }
    fn set_render_state(&self, _s: &PackedRenderStateBits) {
        unimplemented!()
    }
    fn reset_shade(&self) {
        unimplemented!()
    }
    fn set_texture(&self, _id: u32, _stage: i32) {}
    fn f18(&self) -> i32 {
        unimplemented!()
    }
    fn camera_axes(&self) -> [f32; 6] {
        unimplemented!()
    }
    fn draw_primitive_pool(&self, pool: &mut PrimitivePool) -> u64 {
        let f = |o: usize| f32::from_le_bytes(pool.vertices[o..o + 4].try_into().expect("4 bytes"));
        // The second vertex of a quad is the particle's corner `a4`.
        self.0.borrow_mut().push((pool.vertices_used, pool.indices_used, [f(0x18), f(0x1c), f(0x20)]));
        0
    }
    fn set_model_transform(&self, _t: &Transform) {
        unimplemented!()
    }
    fn set_render_state_material(&self, _m: &Material, _a: &mut GSDrawAttributes) {
        unimplemented!()
    }
    fn render_mesh(&self, _m: &ModelMesh) {
        unimplemented!()
    }
    fn model_view(&self) -> crate::model_based_particles_effect::FakePerspectiveView {
        unreachable!()
    }
    fn draw_context(&self) -> &::av_scene3d::draw_context::DrawContext {
        unreachable!()
    }
}

// The simulation stores its particles boxed, so the helper hands out the box directly.
#[allow(clippy::unnecessary_box_returns)]
fn particle(x: f32, alpha: f32) -> Box<EffectsParticle> {
    let mut p = Box::<EffectsParticle>::default();
    p.base.alive = 1;
    p.base.words_4 = [0.5f32.to_bits(), 1.0f32.to_bits()];
    p.base.position_c = Vector3::new(x, 0.0, 0.0);
    // Sizes, alpha, and colour.
    for (off, v) in [(0x28, 1.0f32), (0x2c, 1.0), (0x34, alpha), (0x38, 1.0), (0x3c, 1.0), (0x40, 1.0)] {
        p.tail_words[(off - 0x1c) / 4] = v.to_bits();
    }
    p
}

fn effect() -> ParticlesEffect {
    let e = ParticlesEffect::new();
    let mut d = FxParticlesDescription::new();
    d.base.vectors_b0 = vec![Vector3::new(1.0, 1.0, 1.0)];
    d.base.floats_c8 = vec![1.0];
    d.base.floats_e0 = vec![1.0];
    d.base.floats_f8 = vec![1.0];
    d.base.floats_110 = vec![0.0];
    e.set_description_impl(&e, &Rc::new(d));
    e.set_global_params(Some(Rc::new(GlobalEffectParams::default())));
    e.st.borrow_mut().texture_id = 1;
    e.set_primitive_pool_format_impl(&e.primitive_pool);
    e
}

// The simulation's particle storage is a `Vec<Box<_>>`.
#[allow(clippy::vec_box)]
fn set_particles(e: &ParticlesEffect, ps: Vec<Box<EffectsParticle>>) {
    e.sim.particle_count.set(ps.len().trunc::<i32>());
    *e.sim.particles.borrow_mut() = ps;
}

/// Frame 1 writes three opaque puffs; in frame 2 the first two have faded to alpha 0. Only the
/// third puff may be drawn: before the fix the Draw still covered three quads, the last two
/// being frame 1's puffs at x = 20 and 30 (alive in no frame-2 particle).
#[test]
fn skipped_alpha_zero_particles_leave_no_old_quads_in_the_draw() {
    let e = effect();
    let dc = Dc(RefCell::new(Vec::new()));
    set_particles(&e, vec![particle(10.0, 1.0), particle(20.0, 1.0), particle(30.0, 1.0)]);
    e.render_active_particles_impl(&dc);
    set_particles(&e, vec![particle(10.0, 0.0), particle(20.0, 0.0), particle(40.0, 1.0)]);
    e.render_active_particles_impl(&dc);
    let seen = dc.0.borrow();
    assert_eq!(seen.len(), 2);
    assert_eq!((seen[0].0, seen[0].1), (12, 18), "frame 1: three quads");
    assert_eq!((seen[1].0, seen[1].1), (4, 6), "frame 2: only the visible puff, no stale quad");
    assert_eq!(seen[1].2[0], 40.0, "the one quad drawn is the visible puff's");
}

/// A frame whose particles are all transparent draws nothing (the original drew every reserved
/// slot, i.e. only old quads).
#[test]
fn an_all_transparent_frame_draws_nothing() {
    let e = effect();
    let dc = Dc(RefCell::new(Vec::new()));
    set_particles(&e, vec![particle(10.0, 1.0), particle(20.0, 1.0)]);
    e.render_active_particles_impl(&dc);
    set_particles(&e, vec![particle(10.0, 0.0), particle(20.0, 0.0)]);
    e.render_active_particles_impl(&dc);
    assert_eq!(dc.0.borrow().len(), 1, "frame 2 has no visible quad");
}
