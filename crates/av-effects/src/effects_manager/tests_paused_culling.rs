use super::*;
use crate::particles_description::FxParticlesDescription;
use crate::particles_effect::EffectsParticle;

struct FlatSea;
impl framework::Object for FlatSea {
    framework::interfaces! { FlatSea { dyn framework::Object } }
}
impl FakeTerrainMapInterface for FlatSea {
    fn get_sea_level(&self) -> f32 {
        250.0
    }
}

/// A started plume with two half-lived particles, as the pool holds it.
fn plume(flags: u64) -> Rc<ParticlesEffect> {
    let e = Rc::new(ParticlesEffect::new());
    let mut d = FxParticlesDescription::new();
    d.base.qword_0 = flags;
    d.base.floats_98 = vec![10.0];
    e.set_description_impl(&*e, &Rc::new(d));
    e.set_global_params(Some(Rc::new(GlobalEffectParams::default())));
    *e.terrain.borrow_mut() = Some(Rc::new(FlatSea));
    e.sim.started.set(true);
    for x in [1.0, 5.0] {
        let mut p = Box::<EffectsParticle>::default();
        p.base.alive = 1;
        p.base.words_4 = [0.5f32.to_bits(), 1.0f32.to_bits()];
        p.base.position_c.x = x;
        e.sim.particles.borrow_mut().push(p);
    }
    e.sim.particle_count.set(2);
    e
}

fn pooled(m: &EffectsManager, e: &Rc<ParticlesEffect>) -> i32 {
    m.particles_effects.borrow_mut().push(Some(e.clone()));
    m.particles_effects.borrow().len().trunc::<i32>() - 1
}

/// Runs `frames` zero-time off-screen frames and returns how many updated the effect.
fn paused_frames(m: &EffectsManager, e: &ParticlesEffect, idx: i32, frames: u32) -> u32 {
    let mut updates = 0;
    for _ in 0..frames {
        if !m.repeats_last_culled_update(idx.cast_unsigned() as usize, idx) {
            e.update_impl(e, 0.0, None);
            updates += 1;
        }
    }
    updates
}

fn picture(e: &ParticlesEffect) -> (Vec<(u32, [u32; 2])>, [u32; 6], i32) {
    let particles = e.sim.particles.borrow().iter().map(|p| (p.base.position_c.x.to_bits(), p.base.words_4)).collect();
    (particles, e.st.borrow().emitter_box.map(f32::to_bits), e.sim.particle_count.get())
}

/// A paused off-screen effect stops being updated and ends up exactly like one that was updated
/// every frame. Moving it brings the updates back, so its bounds follow it into view.
#[test]
fn a_paused_effect_settles_and_wakes_when_moved() {
    let m = EffectsManager::new();
    let (skipping, every_frame) = (plume(0), plume(0));
    let idx = pooled(&m, &skipping);
    assert!(paused_frames(&m, &skipping, idx, 10) <= 2);
    for _ in 0..10 {
        every_frame.update_impl(&*every_frame, 0.0, None);
    }
    assert_eq!(picture(&skipping), picture(&every_frame));

    let before = picture(&skipping).1;
    skipping.st.borrow_mut().xf_source.trans_scale[0] += 100.0;
    let updates = paused_frames(&m, &skipping, idx, 10);
    assert!((1..=2).contains(&updates), "{updates}");
    assert_ne!(picture(&skipping).1, before, "the bounds moved with the effect");
}

/// Effects that can act while no time passes are updated every frame.
#[test]
fn effects_with_work_at_zero_time_are_never_skipped() {
    let m = EffectsManager::new();
    let maintained = plume(4);
    let bursting = plume(2);
    let colliding = plume(0x400);
    let starting = plume(0);
    starting.st.borrow_mut().start_had_transition = true;
    let walking = plume(1 << 23);
    walking.st.borrow_mut().random_walk_timer = 0.0;
    let ending = plume(0);
    ending.sim.particle_count.set(0);
    ending.sim.in_delayed_stop.set(true);
    for e in [maintained, bursting, colliding, starting, walking, ending] {
        let idx = pooled(&m, &e);
        for _ in 0..4 {
            assert!(!m.repeats_last_culled_update(idx.cast_unsigned() as usize, idx));
        }
    }
}

/// While paused, off-screen model-based and geometry effects are never updated; a particle effect
/// is still updated until it settles.
#[test]
fn paused_frames_skip_every_off_screen_pool_but_unsettled_particles() {
    let m = EffectsManager::new();
    assert!(m.skips_paused_culled_update(POOL_MODEL_BASED, 1 << 32, 0));
    assert!(m.skips_paused_culled_update(POOL_GEOMETRY, 2 << 32, 0));
    let e = plume(0);
    let idx = pooled(&m, &e);
    assert!(!m.skips_paused_culled_update(POOL_PARTICLES, idx.cast_unsigned() as usize, idx));
}
