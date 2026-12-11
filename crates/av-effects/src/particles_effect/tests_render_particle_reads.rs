//! Pins what the pool render path writes for a description that exercises every branch of the per-particle
//! processing (colour curve, twist, wiggles, velocity stretch, spin, source transform), so reading the description
//! once per render instead of once per particle cannot change a byte.

use super::*;
use crate::particles_description::{FxParticlesDescription, Wiggle};

/// Every pool the render draws: the bytes of the vertices it uses.
struct Dc(RefCell<Vec<Vec<u8>>>);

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
        let used = pool.vertices_used.wrap::<usize>() * pool.stride.wrap::<usize>();
        self.0.borrow_mut().push(pool.vertices[..used].to_vec());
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

/// A particle of `age` / `life` at `pos` with its velocity, sizes, spin, alpha and colour scales.
// The simulation stores its particles boxed, so the helper hands out the box directly.
#[allow(clippy::unnecessary_box_returns)]
fn particle(age: f32, life: f32, pos: [f32; 3], tail: [f32; 10]) -> Box<EffectsParticle> {
    let mut p = Box::<EffectsParticle>::default();
    p.base.alive = 1;
    p.base.words_4 = [age.to_bits(), life.to_bits()];
    p.base.position_c = Vector3::new(pos[0], pos[1], pos[2]);
    for (k, v) in tail.iter().enumerate() {
        p.tail_words[k] = v.to_bits();
    }
    p
}

/// Particles at different ages (start, between curve points, on a point, end), one fully transparent.
// The simulation's particle storage is a `Vec<Box<_>>`.
#[allow(clippy::vec_box)]
fn particles() -> Vec<Box<EffectsParticle>> {
    vec![
        particle(0.0, 2.0, [1.0, 2.0, 3.0], [0.5, -0.25, 1.0, 1.2, 0.8, 0.3, 0.9, 1.0, 0.7, 0.4]),
        particle(0.3, 1.0, [-4.0, 0.5, 7.5], [-1.0, 0.0, 0.25, 0.6, 1.5, 0.0, 0.5, 0.2, 1.0, 1.0]),
        particle(1.0, 2.0, [12.0, -3.0, 0.125], [0.0, 2.0, -0.5, 2.0, 0.5, 0.75, 1.0, 0.9, 0.9, 0.9]),
        particle(0.75, 1.5, [0.0, 0.0, 0.0], [3.0, 1.0, 1.0, 1.0, 1.0, 0.1, 0.0, 1.0, 1.0, 1.0]),
        particle(1.9, 2.0, [6.5, 8.0, -2.0], [0.1, 0.1, 0.1, 0.4, 2.5, 0.5, 0.6, 0.3, 0.6, 0.8]),
        particle(0.05, 0.4, [-7.0, 1.0, -9.0], [-0.5, 0.75, 2.0, 1.1, 1.1, -0.2, 1.0, 1.0, 0.5, 0.25]),
    ]
}

fn effect() -> ParticlesEffect {
    let e = ParticlesEffect::new();
    let mut d = FxParticlesDescription::new();
    d.base.vectors_b0 = vec![Vector3::new(1.0, 0.5, 0.25), Vector3::new(0.2, 0.9, 0.4), Vector3::new(0.7, 0.1, 1.0)];
    d.base.floats_c8 = vec![0.2, 1.0, 0.5];
    d.base.floats_f8 = vec![1.0, 0.6];
    d.base.floats_e0 = vec![0.5, 2.0, 1.0];
    d.base.floats_110 = vec![0.0, 0.25];
    d.base.float_80 = 0.1;
    d.base.float_15c = 0.3;
    d.base.float_20 = 0.7;
    d.base.float_134 = 1.5;
    d.base.wiggles = vec![
        Wiggle { value_0: 1.5, vector_4: Vector3::new(0.1, 0.2, 0.3), vector_10: Vector3::new(0.5, 0.0, -0.25) },
        Wiggle { value_0: -0.75, vector_4: Vector3::new(0.0, 1.0, 0.5), vector_10: Vector3::new(0.0, 0.3, 0.1) },
    ];
    e.set_description_impl(&e, &Rc::new(d));
    e.set_global_params(Some(Rc::new(GlobalEffectParams { size_cap: 3.0, ..GlobalEffectParams::default() })));
    {
        let mut s = e.st.borrow_mut();
        s.texture_id = 1;
        s.camera_axes = [0.8, 0.1, -0.2, 0.05, 0.9, 0.3];
        s.xf_effect.trans_scale = [5.0, 1.0, -3.0, 1.0];
        s.float_params_21c[3] = 0.9;
        s.emission_accumulator = 2.5;
        s.xf_source.flags = 1;
        s.xf_source.rot.rows = [Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(-1.0, 0.0, 0.0)];
        s.xf_source.trans_scale = [10.0, 0.0, -4.0, 1.5];
    }
    e.set_primitive_pool_format_impl(&e.primitive_pool);
    let ps = particles();
    e.sim.particle_count.set(ps.len().trunc::<i32>());
    *e.sim.particles.borrow_mut() = ps;
    e
}

/// FNV-1a over `bytes`.
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Behaviour: the pool render writes, for each particle with non-zero alpha, the quad of its processed corner and
/// half-axes in its packed colour, and leaves the emitter box around every processed position grown by the first
/// width; each quad equals what the per-particle processing gives for that particle on its own.
/// Why: `RenderActiveParticles` calls `ProcessParticle` per particle, which reads the effect's description, global
/// params and transforms; none of them changes during the render.
#[test]
fn pool_render_writes_each_particles_own_processed_quad() {
    let e = effect();
    let dc = Dc(RefCell::new(Vec::new()));
    e.render_active_particles_impl(&dc);
    let drawn = dc.0.borrow();
    assert_eq!(drawn.len(), 1);
    let bytes = &drawn[0];
    let box_after = e.st.borrow().emitter_box;

    // The same particles processed one by one through the public per-particle entry.
    let oracle = effect();
    oracle.st.borrow_mut().emitter_box = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let n = (oracle.desc().base.vectors_b0.len().trunc::<i32>()).wrapping_sub(1);
    let mut quads = Vec::new();
    for p in oracle.sim.particles.borrow().iter() {
        let (mut at, mut a, mut b, mut argb) = (Vector3::default(), Vector3::default(), Vector3::default(), [0u8; 4]);
        oracle.process_particle_argb8(p, n, &mut at, &mut a, &mut b, &mut argb);
        if argb[3] != 0 {
            quads.push((at, a, b, argb));
        }
    }
    assert_eq!(quads.len(), 5, "one particle is transparent");
    assert_eq!(bytes.len(), quads.len() * 0x60);
    let f = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().expect("4 bytes")).to_bits();
    for (q, (at, a, b, argb)) in quads.iter().enumerate() {
        let o = q * 0x60;
        let far = [at.x + b.x, at.y + b.y, at.z + b.z];
        let corners =
            [[at.x + a.x, at.y + a.y, at.z + a.z], [at.x, at.y, at.z], far, [far[0] + a.x, far[1] + a.y, far[2] + a.z]];
        for (k, c) in corners.iter().enumerate() {
            assert!(c.iter().all(|v| v.is_finite()), "quad {q} corner {k}: {c:?}");
            let v = o + k * 0x18;
            assert_eq!([f(v), f(v + 4), f(v + 8)], c.map(f32::to_bits), "quad {q} corner {k}");
            assert_eq!(bytes[v + 0x0c..v + 0x10], argb[..], "quad {q} corner {k} colour");
        }
    }
    let mut expected_box = oracle.st.borrow().emitter_box;
    let grow = oracle.desc().base.floats_e0[0];
    for k in 0..3 {
        expected_box[k] -= grow;
        expected_box[k + 3] += grow;
    }
    assert_eq!(box_after.map(f32::to_bits), expected_box.map(f32::to_bits));
    assert_eq!(fnv(bytes.iter().copied().chain(box_after.iter().flat_map(|v| v.to_le_bytes()))), GOLDEN_RENDER_HASH);
}

/// The render's vertex bytes and emitter box for [`effect`], as the per-particle description read produced them.
const GOLDEN_RENDER_HASH: u64 = 0x91dd_3d5e_37d5_3c31;
