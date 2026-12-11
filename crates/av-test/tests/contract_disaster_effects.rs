//! B0393 / B0394 contracts on London/Kensington: the robot attack and the wind turbine's blades are effects from the effects directory, run through the effects manager on the game's own data.
//! - The robot (exemplar `RobotAttack`, effect name `robot_attack`) has no disaster manager of its own and is not in the disaster layer's init list, so the effect-disaster control starts its control effect `robot_attack_control` through the effect manager. That effect is a chain of model-based particle systems: `robot_landFX` -> `robot_walkFX` -> `robot_firefx` -> ... -> `robot_flyFX`, flagged for component creation from its description.
//! - The turbine's blades are the effect `windmill` (the `Effect_windmill` prop of the lot `Up2x1_WindPower`): the particle `windmill_towerFX` whose slave effect holds `windmill_blades`, a model-based particle with a static model (one 3D frame) turned by a spin curve [0, 10] over its 20 s life.
//!   The Lua scenarios `robot`, `ufo` and `wind_turbine_spin` capture the robot, the UFO and the spinning blades in both builds on master 9c7e37f5.
//!   The debug kernel's frames take longer than the animation tick manager's max delta (500000 us), so every effects tick here is 0.5 s: the tests count ticks, not seconds.
//!   The game runs on a 64 MB-stack thread in a child process that ends with `_exit`, as `tests/contract_demolish.rs`.

use framework::object::RoleLookup;
use std::io::Write;
use std::rc::Rc;

use av_effects::effects_manager::EffectsManager;
use av_effects::model_based_particles_effect::{ModelBasedParticlesEffectObj, ParticlesEffectBase};
use av_iface::prelude::ctx;
use av_iface::{DisasterManagerEffectInterface, Transform, Vector3, VisualEffectInterface};
use av_testkit::{Original, original};
use framework::cast::*;

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the
/// region and `LoadCity` "Kensington" (as tests/determinism.rs).
fn enter_kensington(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)?;
    k.load_city("Kensington")?;
    Ok(())
}

/// Runs `run` in a child process of this test binary, on the game thread.
fn in_child(name: &str, run: impl FnOnce(&av_test::Kernel) -> Result<(), String> + Send + 'static) {
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{name}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above.
    unsafe { std::env::set_var("TZ", "UTC") };
    let name = name.to_string();
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|k| run(&k));
            let code = match r {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{name}: {e}");
                    1
                }
            };
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors.
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}

fn effects_manager() -> Result<Rc<EffectsManager>, String> {
    let em = ctx().try_effects_manager().ok_or("no effects manager")?;
    em.role::<EffectsManager>().ok_or_else(|| "spEffectsManager is not cSC4EffectsManager".to_string())
}

/// The description name of a model-based particle system.
fn system_name(e: &ModelBasedParticlesEffectObj) -> String {
    e.base.description().map_or_default(|d| String::from_utf8_lossy(&d.base.string_1d0).to_string())
}

/// The active model-based systems whose name starts with `prefix`.
fn systems(m: &EffectsManager, prefix: &str) -> Vec<Rc<ModelBasedParticlesEffectObj>> {
    let pool = m.model_based_effects.borrow();
    m.active_model_based
        .borrow()
        .iter()
        .filter_map(|&i| pool.get(i.wrap::<usize>()).cloned().flatten())
        .filter(|e| system_name(e).starts_with(prefix))
        .collect()
}

/// The point on the terrain under the view's centre, as the tool picks it, in the tool's
/// transform: identity rotation, the point with the translation flag set, as its `MoveToPick` sets
/// it.
fn view_centre_transform() -> (Transform, Vector3) {
    let city = ctx().city();
    let cells = (city.size_x() / 16.0).trunc_sat::<u32>();
    let (cx, cz) = av_test::ui::map_center(cells, cells).unwrap_or((cells / 2, cells / 2));
    let (x, z) = (cx.to_f32_lossy() * 16.0 + 8.0, cz.to_f32_lossy() * 16.0 + 8.0);
    let y = ctx().try_terrain_map().map_or(0.0, |t| t.get_altitude(x, z));
    let mut t = Transform::default();
    t.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
    t.trans_scale = [x, y, z, 1.0];
    t.flags = 1;
    (t, Vector3 { x, y, z })
}

fn create_effect(name: &str) -> Result<Rc<dyn VisualEffectInterface>, String> {
    let em = ctx().try_effects_manager().ok_or("no effects manager")?;
    let mut v = None;
    if !em.create_visual_effect_by_name(name, &mut v) {
        return Err(format!("no effect {name} in the effects directory"));
    }
    v.ok_or_else(|| format!("CreateVisualEffect({name}) gave null"))
}

/// The robot: placed and started as the effect-disaster tool does it, its landing system emits
/// one live particle with the robot's model, and the chain hands the particle on to the walk
/// system, which takes over (the robot walks in the city).
fn robot_lands_and_walks(k: &av_test::Kernel, chain: Original, hand_off: Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.frames(2);
    let m = effects_manager()?;
    let v = create_effect("robot_attack_control")?;
    let (t, p) = view_centre_transform();
    v.set_source_transform(&t);
    let layer = ctx().city().get_disaster_layer().ok_or("no disaster layer")?;
    let mgr = layer.get_disaster_manager(0x6a7b4397).ok_or("no effect disaster manager 0x6a7b4397")?;
    let fx =
        mgr.role::<dyn DisasterManagerEffectInterface>().ok_or("0x6a7b4397 is not a cISC4DisasterManagerEffect")?;
    let _inst = fx.start_disaster_effect(Some(&v), &p, 0xca9c3da7).ok_or("StartDisasterEffect gave null")?;
    k.frames(1);
    let land = systems(&m, "robot_landFX");
    let land = land.first().ok_or("no robot_landFX system")?;
    if land.effect().sim.particle_count.get() != 1 || land.model().is_none() {
        return Err(format!(
            "{chain}: robot_landFX has {} particles, model {} (want the robot falling with its model)",
            land.effect().sim.particle_count.get(),
            land.model().is_some()
        ));
    }
    let walk = land.chain().ok_or_else(|| format!("{chain}: robot_landFX is not chained"))?;
    if system_name(&walk) != "robot_walkFX" {
        return Err(format!("{chain}: robot_landFX chains to {}", system_name(&walk)));
    }
    let walked = k.frames_until(60, |_| walk.effect().sim.particle_count.get() > 0);
    if !walked || walk.model().is_none() {
        return Err(format!("{hand_off}: the walk system never got the robot (model {})", walk.model().is_some()));
    }
    Ok(())
}

/// Started at a point of the city, the robot attack lands there and walks: a model-based particle carrying the robot's model moves through the chain of its systems.
/// Why: B0393 (the owner never saw the robot); the robot is this chain of the effects directory, started by the effect-disaster tool.
#[test]
fn robot_attack_lands_and_walks() {
    let chain = original!(
        "cSC4EffectsManager::CreateComponentFromDescription",
        "record flag +0x20 bit 1 chains each model-based copy after the last (SetChainSystem + SuppressEmission)"
    );
    let hand_off = original!(
        "cSC4ModelBasedParticlesEffect::HandOffParticleToChainSystem",
        "a particle at the end of its life is reborn in the chained system"
    );
    in_child("robot_attack_lands_and_walks", move |k| robot_lands_and_walks(k, chain, hand_off));
}

/// The windmill: started at a point, its blade system keeps one particle whose spin angle
/// (spin * curve at age / life) grows with the particle's age.
fn windmill_blades_turn(k: &av_test::Kernel, spin: Original) -> Result<(), String> {
    enter_kensington(k)?;
    k.frames(2);
    let m = effects_manager()?;
    let before: Vec<usize> = systems(&m, "").iter().map(|e| Rc::as_ptr(e) as usize).collect();
    let v = create_effect("windmill")?;
    let (t, _) = view_centre_transform();
    v.set_source_transform(&t);
    v.start(av_iface::VisualEffectTransitionType(0));
    // The blades: the new unnamed model-based system with a spin curve (windmill_blades).
    let angle = |e: &ModelBasedParticlesEffectObj| -> Option<f32> {
        let d = e.base.description()?;
        let c = &d.base.floats_110;
        let l = e.effect().sim.particles.borrow();
        let p = l.first()?;
        let x = (c.len() - 1).to_f32_lossy() * (p.age() / p.life());
        let i = (x.floor().trunc_sat::<usize>()).min(c.len() - 1);
        let k = if i + 1 < c.len() { c[i] + (x - i.to_f32_lossy()) * (c[i + 1] - c[i]) } else { c[i] };
        Some(p.spin() * k)
    };
    k.frames(2);
    let blades = systems(&m, "")
        .into_iter()
        .filter(|e| !before.contains(&(Rc::as_ptr(e) as usize)))
        .find(|e| e.base.description().is_some_and(|d| d.base.floats_110.len() >= 2 && d.base.floats_110[1] != 0.0))
        .ok_or("no blade system (a model-based system with a spin curve) after starting windmill")?;
    if blades.model().is_none() {
        return Err("the blade system has no model".into());
    }
    let a0 = angle(&blades).ok_or("the blade system has no particle")?;
    k.frames(4);
    let a1 = angle(&blades).ok_or("the blade particle died")?;
    if !(a1 > a0) {
        return Err(format!("{spin}: the blades' turn stays at {a0} -> {a1}"));
    }
    eprintln!("windmill blades: {a0} -> {a1} turns");
    Ok(())
}

/// The wind turbine's blades turn: their particle's spin grows with its age.
/// Why: B0394 (the owner saw them still); the blades turn along this curve.
#[test]
fn windmill_blades_turn_with_age() {
    let spin = original!(
        "cSC4ModelBasedParticlesEffect::ProcessModelParticle",
        "the rotation about y by spin (+0x30) * curve +0x110 at the particle's age, times 2 pi"
    );
    in_child("windmill_blades_turn_with_age", move |k| windmill_blades_turn(k, spin));
}
